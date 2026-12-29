// The instant username while the own contest is open (DP1-09 D4 reversed, DP1-10 D13): the vote's
// length per network, what became of a registration's temporary name (the guards on a names read),
// the offer's conditions and the Join page's gate.

import { describe, expect, it } from "vitest";
import type { IdentitySummary, NameAvailability, NetworkKind, RegistrationStatus } from "../api/generated/types";
import { contestRow, INSTANT_COPY, instantOffer, needsTemporaryLookup, registrationOffered, shownName, temporaryOutcome, VOTE_COPY, VOTE_POLL_MS, voteLeft, voteDuration, type AskedTemporary, type InstantInputs, type NamesRead } from "./instantOffer";

const ROW_AT = 1_800_000_000;

const row = (r: Partial<RegistrationStatus> = {}): RegistrationStatus => ({
  draft: "reg-1",
  phase: "contested",
  label: "alice",
  temporaryLabel: "alice2",
  identity: "A",
  txid: null,
  waiting: null,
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
  createdAt: ROW_AT - 60,
  updatedAt: ROW_AT,
  ...r,
});

const summary = (s: Partial<IdentitySummary> = {}): IdentitySummary => ({
  identity: "A",
  index: 0,
  names: [],
  mainName: null,
  namesUpdating: false,
  namesCheck: null,
  isMain: true,
  balance: "5000000000",
  balanceAsOf: null,
  balanceStale: false,
  hasDashpayKeys: true,
  profile: null,
  unverified: false,
  creditLevel: "ok",
  ...s,
});

const FREE: NameAvailability = { kind: "available", contested: false, votePollMs: null };
const OWNED: NameAvailability = { kind: "taken", owner: "A" };

/** A read that started `afterSecs` after the row last changed, answering `s`; DPNS says the
 * temporary label is free unless `temporary` says otherwise. */
const read = (afterSecs: number, s: Partial<IdentitySummary> = {}, temporary: NameAvailability | undefined = FREE): NamesRead => ({
  startedAt: (ROW_AT + afterSecs) * 1000,
  identities: [summary(s)],
  temporary,
});

describe("voteLeft: how long a name's vote runs from now", () => {
  const NOW = 1_800_000_000;
  const open = (endsAt: number | null) => ({ kind: "contestOpen" as const, endsAt, contenders: 1, joinable: true });

  it("a name nobody asked for: a whole vote", () => {
    expect(voteLeft("mainnet", { kind: "available", contested: true, votePollMs: 1_209_600_000 }, NOW)).toBe("2 weeks");
    expect(voteLeft("testnet", { kind: "available", contested: true, votePollMs: null }, NOW)).toBe("1 hour 30 minutes");
  });

  it("an open contest: the time left, never a whole vote when its end is past or unknown", () => {
    expect(voteLeft("mainnet", open(NOW + 3 * 86_400), NOW)).toBe("3 days");
    for (const endsAt of [null, NOW - 1, NOW]) expect(voteLeft("mainnet", open(endsAt), NOW), String(endsAt)).toBeNull();
  });

  it("no answer about the name: no time", () => {
    expect(voteLeft("mainnet", { kind: "unknown" }, NOW)).toBeNull();
    expect(voteLeft("mainnet", undefined, NOW)).toBeNull();
  });

  it("the offer then leaves the time out", () => {
    expect(INSTANT_COPY.offer("alice", null)).toEqual([
      "While “alice” is out for a vote, you can create an instant username to use now.",
      "If the vote approves your username, you keep both.",
    ]);
  });
});

describe("voteDuration: Platform's vote poll per network (dpp_voting_versions v2)", () => {
  it("mainnet: two weeks from the engine's value", () => {
    expect(voteDuration("mainnet", 1_209_600_000)).toBe("2 weeks");
  });

  it("testnet: 90 minutes from the engine's value", () => {
    expect(voteDuration("testnet", 5_400_000)).toBe("1 hour 30 minutes");
  });

  it("falls back to the renderer's table when the engine sends null", () => {
    expect(VOTE_POLL_MS.mainnet).toBe(1_209_600_000);
    expect(voteDuration("mainnet", null)).toBe("2 weeks");
    expect(voteDuration("testnet", null)).toBe("1 hour 30 minutes");
  });

  it("falls back to the renderer's table when ms is omitted", () => {
    expect(voteDuration("mainnet")).toBe("2 weeks");
    expect(voteDuration("regtest")).toBe("1 hour 30 minutes");
  });

  it("falls back to the table, then to \"about two weeks\" for an unknown network", () => {
    expect(voteDuration("testnet", undefined)).toBe("1 hour 30 minutes");
    expect(voteDuration("mainnet", null)).toBe("2 weeks");
    expect(voteDuration("other" as NetworkKind, null)).toBe("about two weeks");
    expect(voteDuration("other" as NetworkKind, undefined)).toBe("about two weeks");
  });

  it("goes into the offer's body, the MG copy verbatim", () => {
    expect(INSTANT_COPY.offer("alice", voteDuration("mainnet", 1_209_600_000))).toEqual([
      "Your username will be voted on for 2 weeks. Get a similar username you can use right away.",
      "If the vote approves your username, you keep both.",
    ]);
  });
});

it("uses the recorded temporary name result before a names read succeeds", () => {
  const failed = row({ temporaryNameOutcome: "name.taken" });
  expect(temporaryOutcome(failed, read(5, { namesCheck: "failed" }))).toBe("failed");
  expect(needsTemporaryLookup(failed, read(5))).toBe(false);
  expect(instantOffer(summary({ namesCheck: "failed" }), null, {
    offered: true,
    nameCredits: "1000",
    asked: { label: "alice2", outcome: "failed", recorded: true },
  })).toEqual({ kind: "failed", label: "alice2", short: false });
  expect(temporaryOutcome(row({ temporaryNameOutcome: "registered" }), undefined)).toBeNull();
});

it("drops a previously registered temporary name after its ownership transfers", () => {
  const registered = row({ temporaryNameOutcome: "registered" });
  expect(temporaryOutcome(registered, read(5, { names: ["alice2"] }, { kind: "taken", owner: "A" }))).toBe("owned");
  const transferred = read(6, { names: ["alice2"] }, { kind: "taken", owner: "B" });
  expect(temporaryOutcome(registered, transferred)).toBeNull();
  expect(temporaryOutcome(row(), transferred)).toBeNull();
  expect(needsTemporaryLookup(registered, read(6))).toBe(true);
});

describe("temporaryOutcome: only a names read started after the row reached Contested", () => {
  it("a read started after the row changed, without the name: failed", () => {
    expect(temporaryOutcome(row(), read(1))).toBe("failed");
    expect(temporaryOutcome(row({ phase: "done" }), read(60))).toBe("failed");
  });

  it("propagation lag: the first read (in flight at the change) lacks the name, the next has it; no failure ever", () => {
    expect(temporaryOutcome(row(), read(-2))).toBeNull();
    expect(temporaryOutcome(row(), read(0))).toBeNull();
    expect(temporaryOutcome(row(), read(3, { names: ["alice2"], mainName: "alice2" }, OWNED))).toBe("owned");
  });

  it("a read started in the same second as the change says nothing (the row's time is whole seconds)", () => {
    expect(temporaryOutcome(row(), { startedAt: ROW_AT * 1000 + 999, identities: [summary()], temporary: FREE })).toBeNull();
    expect(temporaryOutcome(row(), { startedAt: (ROW_AT + 1) * 1000, identities: [summary()], temporary: FREE })).toBe("failed");
  });

  it("a failed read (none answered) says nothing, neither owned nor failed", () => {
    expect(temporaryOutcome(row(), undefined)).toBeNull();
  });

  it("a write the engine still holds as pending is no failure: DPNS must say the label is free or another's", () => {
    expect(needsTemporaryLookup(row(), { ...read(5), temporary: undefined })).toBe(true);
    // The identities lack it, but DPNS was not asked or could not say: nothing.
    expect(temporaryOutcome(row(), { ...read(5), temporary: undefined })).toBeNull();
    expect(temporaryOutcome(row(), read(5, {}, { kind: "unknown" }))).toBeNull();
    // The write landed (the engine hides it while pending): the identity's own, so no failure.
    expect(temporaryOutcome(row(), read(5, {}, { kind: "taken", owner: "A" }))).toBeNull();
    expect(temporaryOutcome(row(), read(5, {}, { kind: "taken", owner: null }))).toBeNull();
    // Free, or another identity's: it failed.
    expect(temporaryOutcome(row(), read(5, {}, FREE))).toBe("failed");
    expect(temporaryOutcome(row(), read(5, {}, { kind: "taken", owner: "B" }))).toBe("failed");
    // A read that holds the name, or says nothing yet, needs no lookup.
    expect(needsTemporaryLookup(row(), read(5, { names: ["alice2"] }))).toBe(true);
    expect(needsTemporaryLookup(row(), read(0))).toBe(false);
  });

  it("names not settled say nothing", () => {
    expect(temporaryOutcome(row(), read(5, { namesUpdating: true }))).toBeNull();
    expect(temporaryOutcome(row(), read(5, { namesCheck: "pending" }))).toBeNull();
    expect(temporaryOutcome(row(), read(5, { namesCheck: "failed" }))).toBeNull();
    expect(temporaryOutcome(row(), { startedAt: (ROW_AT + 5) * 1000, identities: [], temporary: FREE })).toBeNull();
  });

  it("owned under DPNS's homograph folding, even from a stale read", () => {
    expect(temporaryOutcome(row(), read(-10, { names: ["AL1CE2"] }, OWNED))).toBe("owned");
  });

  it("nothing for a row that asked for none or has not reached its contest", () => {
    expect(temporaryOutcome(row({ temporaryLabel: null }), read(5))).toBeNull();
    expect(temporaryOutcome(row({ phase: "nameRequested" }), read(5))).toBeNull();
    expect(temporaryOutcome(row({ phase: "failed" }), read(5))).toBeNull();
    expect(temporaryOutcome(row({ identity: null }), read(5))).toBeNull();
  });

  it("contestRow: the identity's last registration of the label that asked for a temporary name", () => {
    const rows = [row({ draft: "a" }), row({ draft: "b", temporaryLabel: null }), row({ draft: "c", identity: "B" }), row({ draft: "d", phase: "failed" })];
    expect(contestRow(rows, "A", "ALICE")?.draft).toBe("a");
    // A failed request of the same label never hides the offer: only a row that reached its contest counts.
    expect(contestRow([row({ phase: "failed" }), row({ phase: "nameRequested" })], "A", "alice")).toBeUndefined();
    expect(contestRow(rows, "A", "bob")).toBeUndefined();
  });
});

describe("instantOffer: the card's and the request's offer while the contest is open", () => {
  const on: InstantInputs = { offered: true, nameCredits: "2000000000", asked: null };

  it("offers Create instant username to an identity with no other name", () => {
    expect(instantOffer(summary(), null, on)).toEqual({ kind: "create" });
  });

  it("gated by the Join page's gate, never by the network", () => {
    expect(instantOffer(summary(), null, { ...on, offered: false })).toBeNull();
    expect(instantOffer(summary(), null, undefined)).toBeNull();
    expect(registrationOffered({ watchOnly: true })).toBe(false);
    expect(registrationOffered(undefined)).toBe(false);
    // A mainnet wallet with its keys: registration from the Dash wallet is live there.
    const mainnetWallet = { watchOnly: false, network: "mainnet" };
    expect(registrationOffered(mainnetWallet)).toBe(true);
  });

  it("nothing while the names are unsettled or a temporary name is held", () => {
    expect(instantOffer(undefined, null, on)).toBeNull();
    expect(instantOffer(summary({ namesUpdating: true }), null, on)).toBeNull();
    expect(instantOffer(summary({ namesCheck: "failed" }), null, on)).toBeNull();
    expect(instantOffer(summary(), "alice2", on)).toBeNull();
  });

  it("credits short of a name: Top up", () => {
    expect(instantOffer(summary({ balance: "1999999999" }), null, on)).toEqual({ kind: "short" });
    expect(instantOffer(summary({ balance: "2000000000" }), null, on)).toEqual({ kind: "create" });
    // Unknown either way: offer it; the credits path says what it costs.
    expect(instantOffer(summary({ balance: null }), null, on)).toEqual({ kind: "create" });
    expect(instantOffer(summary({ balance: "1" }), null, { ...on, nameCredits: null })).toEqual({ kind: "create" });
  });

  it("nothing while the registrations are not read, so a failed temporary name never flashes Create", () => {
    expect(instantOffer(summary(), null, { ...on, asked: undefined })).toBeNull();
    expect(instantOffer(summary(), null, { ...on, asked: null })).toEqual({ kind: "create" });
  });

  it("a registration's temporary name: Try again once it failed, Top up first when credits fall short", () => {
    expect(instantOffer(summary(), null, { ...on, asked: { label: "alice2", outcome: "failed" } })).toEqual({ kind: "failed", label: "alice2", short: false });
    expect(instantOffer(summary({ balance: "1" }), null, { ...on, asked: { label: "alice2", outcome: "failed" } })).toEqual({ kind: "failed", label: "alice2", short: true });
    expect(instantOffer(summary(), null, { ...on, asked: { label: "alice2", outcome: null } })).toBeNull();
    expect(instantOffer(summary(), null, { ...on, offered: false, asked: { label: "alice2", outcome: "failed" } })).toBeNull();
  });

  it("the copy", () => {
    expect(VOTE_COPY.instantHint("alice")).toBe("While “alice” is out for a vote, you can create an instant username to use now.");
    expect(INSTANT_COPY.failure("alice2")).toBe("“alice2” couldn't be registered, so you have no username to use during the vote.");
    expect(INSTANT_COPY.success("alice2", "alice")).toBe(
      "Until then, friends can find you as “alice2”. If you win “alice”, you keep both.",
    );
    expect(VOTE_COPY.wonMain("alice", "alice2")).toBe("“alice” is now your main username. Your instant username “alice2” stays yours too.");
    expect(INSTANT_COPY.confirm("alice2")).toBe("Instant username: @alice2");
  });
});

describe("shownName: the main identity's name as My profile shows it", () => {
  const asked = (outcome: AskedTemporary["outcome"]): Pick<InstantInputs, "asked"> => ({ asked: { label: "alice2", outcome } });
  it("shows any name with no open contest, or when the registration asked for no temporary name", () => {
    expect(shownName("alice2", undefined)).toBe("alice2");
    expect(shownName("alice007", { asked: null })).toBe("alice007");
  });
  it("hides every name while the registrations are unread", () => {
    expect(shownName("alice007", { asked: undefined })).toBeNull();
  });
  it("hides the temporary name until it is owned, and shows another name", () => {
    expect(shownName("alice2", asked(null))).toBeNull();
    expect(shownName("ALICE2", asked("failed"))).toBeNull();
    expect(shownName("alice2", asked("owned"))).toBe("alice2");
    expect(shownName("bob", asked(null))).toBe("bob");
  });
  it("keeps no name as no name", () => {
    expect(shownName(null, undefined)).toBeNull();
    expect(shownName("", { asked: null })).toBeNull();
  });
});
