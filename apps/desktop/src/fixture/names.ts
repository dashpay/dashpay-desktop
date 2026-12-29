// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's contested DPNS names (MG-11 over MG-07 §1): what `contested_names` reads is MG-07's
// fixture (two contests, three voters with mixed keys and choices) as dw-app converts it, held
// equal to vectors/governance.json by names.test.ts (dw-app's governance_vectors test writes it
// from rust/crates/dw-engine/tests/fixtures/mg07). `vote_name` refuses as the facade does (its
// whole-call order, MG-07 §3) and counts a vote as Drive does (one choice per masternode and
// label, its weight moved from the old choice, the same choice again `already_voted`, at most
// `votesAllowed` votes). A scenario changes values in that record, never its shape.

import type { AppError } from "../api/generated/commands";
import type { ContestedName, ContestedNames, NameChoice, NameRejectionName, NameVoteCast, ThemeName } from "../api/generated/types";
import { sameChoice } from "../governance/names";
import type { Handlers } from "./handlers";
import type { FixtureGrant, FixtureWallet, World } from "./scenarios";
import { FIXTURE_NOW, secs } from "./wallet";

const NOW = secs(FIXTURE_NOW);
const HEX64 = /^[0-9a-f]{64}$/;
/** DPNS's contested normalized label (MG-07 §2): 3–19 of `a-hj-km-np-z01-`, no `-` at an end. */
const LABEL = /^[a-hj-km-np-z01][a-hj-km-np-z01-]{1,17}[a-hj-km-np-z01]$/;
const BASE58 = /^[1-9A-HJ-NP-Za-km-z]{43,44}$/;

/** The two contenders of MG-07's fixture. */
export const ID_1 = "8ZtWrmgDwJHJnwyoNNsCs5CbE5LedD8eKzmTzpRzR97P";
export const ID_2 = "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF";
/** A 63-character unhyphenated contender spelling for issue 597 layout regression checks. */
export const LONG_CONTEST_LABEL = "dashpaycommunitytreasurygovernanceusernameproposalexample123456";
/** The voters: a regular masternode, an evonode, a PoSe-banned masternode with an attached key
 * (the governance fixture's MN_A–MN_C). */
export const VOTER_A = "a1".repeat(32);
export const VOTER_B = "b2".repeat(32);
export const VOTER_C = "c3".repeat(32);

/** MG-07's `contested_names.json` through dw-app's conversion. */
export const FIXTURE_NAMES: ContestedNames = {
  contests: [
    {
      label: "a11ce",
      endsAt: 1_800_003_600,
      own: false,
      contenders: [
        { identity: ID_1, votes: 9, name: "Alice" },
        // No document came back for it: it shows by its id (MG-11 F1).
        { identity: ID_2, votes: 4, name: null },
      ],
      lockVotes: 5,
      abstainVotes: 0,
      contendersComplete: true,
    },
    {
      label: "dash-pay",
      endsAt: 1_800_090_000,
      own: false,
      contenders: [{ identity: ID_2, votes: 0, name: "Dash-Pay" }],
      lockVotes: 0,
      abstainVotes: 4,
      contendersComplete: true,
    },
  ],
  voters: [
    {
      proTxHash: VOTER_A,
      kind: "regular",
      weight: 1,
      valid: true,
      key: { kind: "keychain", index: 0 },
      current: [
        {
          label: "a11ce",
          choice: { kind: "towardsIdentity", identity: ID_1 },
          votesUsed: 2,
        },
      ],
    },
    {
      proTxHash: VOTER_B,
      kind: "evonode",
      weight: 4,
      valid: true,
      key: { kind: "keychain", index: 3 },
      current: [
        { label: "a11ce", choice: { kind: "lock" }, votesUsed: 5 },
        { label: "dash-pay", choice: { kind: "abstain" }, votesUsed: 1 },
      ],
    },
    {
      proTxHash: VOTER_C,
      kind: "regular",
      weight: 1,
      valid: false,
      key: { kind: "attached" },
      current: [],
    },
  ],
  votesAllowed: 5,
  nextCursor: null,
};

export interface NamesWorld {
  /** What `contested_names` answers (the open contests are those whose `endsAt` it read ahead). */
  names: ContestedNames;
  /** Optional page size for paginated fixture scenarios; `undefined` returns every contest in one page. */
  pageSize?: number;
  /** When set, the next paginated call (`cursor !== null`) fails once with `platform.unavailable`. */
  failNextPageOnce?: boolean;
  /** Both calls fail as a whole: SPV has no masternode list, or Platform can't be reached. */
  unavailable: "list" | "platform" | null;
  /** `vote_name` answers these masternodes with this `rejected` reason, after the broadcast, instead of counting. */
  refuse: Record<string, NameRejectionName>;
  /** An `unconfirmed` answer whose vote Platform did take: the next read shows it (MG-07 D7). */
  unconfirmedLands: boolean;
  /** Platform goes down once a vote went out: later reads fail (Check again's failure, D25). */
  downAfterVote: boolean;
}

export const newNamesWorld = (): NamesWorld => ({
  names: structuredClone(FIXTURE_NAMES),
  unavailable: null,
  refuse: {},
  downAfterVote: false,
  unconfirmedLands: false,
});

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });

/** A stable 64-hex "transition hash" (FNV-1a, repeated). */
function transitionHash(text: string): string {
  let x = 0x811c9dc5;
  for (const ch of text) x = Math.imul(x ^ ch.charCodeAt(0), 0x01000193) >>> 0;
  return x.toString(16).padStart(8, "0").repeat(8);
}

function readable(n: NamesWorld) {
  if (n.unavailable === "list") throw fail("governance.list_unavailable", "masternode list unavailable");
  if (n.unavailable === "platform") throw fail("platform.unavailable", "fixture: Platform can't be reached");
}

/** Moves `weight` from the voter's old choice to its new one in the contest's tally. */
function move(c: ContestedName, from: NameChoice | null, to: NameChoice, weight: number) {
  const add = (choice: NameChoice, by: number) => {
    if (choice.kind === "lock") c.lockVotes = (c.lockVotes ?? 0) + by;
    else if (choice.kind === "abstain") c.abstainVotes = (c.abstainVotes ?? 0) + by;
    else {
      const x = c.contenders.find((k) => k.identity === choice.identity);
      if (x) x.votes = (x.votes ?? 0) + by;
    }
  };
  if (from) add(from, -weight);
  add(to, weight);
}

export function nameHandlers({
  wallet,
  grant,
  useGrant,
}: {
  wallet: (w: World, walletId: string) => FixtureWallet;
  grant: (w: World, id: string, walletId: string, kinds: ("spend" | "governance")[]) => FixtureGrant | null;
  useGrant: (w: World, id: string) => void;
}): Handlers {
  return {
    governance_contested_names: ({ walletId, cursor }, { world }) => {
      const n = world.governance.names;
      let after: [number, string] | null = null;
      if (cursor !== null && cursor !== undefined) {
        const sep = cursor.indexOf(":");
        const msStr = sep > 0 ? cursor.slice(0, sep) : "";
        const label = sep > 0 ? cursor.slice(sep + 1) : "";
        if (!/^\d+$/.test(msStr) || !label || label.length > 63 || /[:\s]/.test(label)) {
          throw fail("invalid_argument", "malformed contested names cursor");
        }
        after = [Number(msStr), label];
      }
      // The facade's order: invalid arguments, the masternode list, the wallet, then Platform.
      if (n.unavailable === "list") readable(n);
      wallet(world, walletId);
      readable(n);
      if (after && n.failNextPageOnce) {
        n.failNextPageOnce = false;
        throw fail("platform.unavailable", "fixture: Platform can't be reached");
      }
      if (!n.pageSize) return structuredClone(n.names);
      const all = n.names.contests;
      const start = after
        ? all.findIndex((c) => {
            const ms = c.endsAt * 1000;
            return ms > after[0] || (ms === after[0] && c.label > after[1]);
          })
        : 0;
      const slice = start < 0 ? [] : all.slice(start, start + n.pageSize);
      const hasMore = start >= 0 && start + n.pageSize < all.length;
      const last = slice[slice.length - 1];
      const labels = new Set(slice.map((c) => c.label));
      return {
        contests: structuredClone(slice),
        voters: structuredClone(n.names.voters).map((v) => ({
          ...v,
          current: v.current.filter((s) => labels.has(s.label)),
        })),
        votesAllowed: n.names.votesAllowed,
        nextCursor: hasMore && last ? `${last.endsAt * 1000}:${last.label}` : null,
      };
    },
    governance_vote_name: ({ walletId, label, choice, masternodes, grant: grantId }, { world }) => {
      const n = world.governance.names;
      if (!LABEL.test(label) || (choice.kind === "towardsIdentity" && !BASE58.test(choice.identity)))
        throw fail("invalid_argument", "a label that cannot be contested, or a malformed identity");
      if (masternodes.length === 0 || new Set(masternodes).size !== masternodes.length || masternodes.some((m) => !HEX64.test(m)))
        throw fail("invalid_argument", "no masternodes, or a malformed or repeated proTxHash");
      readable(n);
      const contest = n.names.contests.find((c) => c.label === label);
      if (!contest)
        throw fail("governance.contest_not_found", `no contest for ${label}`, {
          kind: "contestLabel",
          label,
        });
      if (NOW >= contest.endsAt) throw fail("governance.contest_closed", `fixture: the contest for ${label} takes no more votes`, { kind: "contestLabel", label });
      if (choice.kind === "towardsIdentity" && !contest.contenders.some((c) => c.identity === choice.identity))
        throw fail("governance.not_a_contender", `${choice.identity} is not a contender`, { kind: "contender", identity: choice.identity });
      wallet(world, walletId);
      if (!grant(world, grantId, walletId, ["governance"])) throw fail("platform.grant_invalid", "grant invalid");
      useGrant(world, grantId);
      const allowed = n.names.votesAllowed;
      const casts: NameVoteCast[] = masternodes.map((proTxHash) => {
        const transition = transitionHash(`${proTxHash}:${label}:${JSON.stringify(choice)}`);
        const voter = n.names.voters.find((v) => v.proTxHash === proTxHash);
        if (!voter)
          return {
            proTxHash,
            transition: null,
            rejected: "unknown_masternode",
          };
        let state = voter.current.find((s) => s.label === label);
        const same = sameChoice(state?.choice, choice);
        // The engine's local limit (MG-07 D6, D18): nothing is sent.
        if ((state?.votesUsed ?? 0) >= allowed)
          return {
            proTxHash,
            transition: null,
            rejected: same ? "already_voted" : "vote_limit",
          };
        // Drive's 40304 for the same choice again, after the broadcast.
        if (same) return { proTxHash, transition, rejected: "already_voted" };
        const refused = n.refuse[proTxHash];
        if (refused && !(refused === "unconfirmed" && n.unconfirmedLands)) return { proTxHash, transition, rejected: refused };
        if (!state) voter.current.push((state = { label, choice: null, votesUsed: 0 }));
        move(contest, state.choice, choice, voter.weight);
        state.choice = structuredClone(choice);
        // An unproved vote that did land is counted by Platform, not by this app (MG-07 D7).
        if (refused === "unconfirmed") return { proTxHash, transition, rejected: "unconfirmed" };
        state.votesUsed += 1;
        return { proTxHash, transition, rejected: null };
      });
      if (n.downAfterVote) n.unavailable = "platform";
      return casts;
    },
  };
}

// ---------------------------------------------------------------- scenarios

const A11CE = "a11ce";
const contest = (n: NamesWorld, label: string) => n.names.contests.find((c) => c.label === label)!;

/** `base` builds the governance base world with `names` patched in. */
export function nameScenarios(base: (theme: ThemeName | null, patch?: (n: NamesWorld) => void) => World) {
  return {
    /** MG-07's fixture as it is: two contests, three voters (one evonode at its vote limit on a11ce, one
     * banned masternode with an attached key). */
    names: (t: ThemeName | null) => base(t),
    "names-owned": (t: ThemeName | null) => base(t, (n) => {
      const [alice, dashPay] = n.names.contests;
      const identity = "B".repeat(43);
      n.names.contests = [
        { ...alice, label: "c0ra", own: true, endsAt: NOW, contenders: [{ identity, votes: 9, name: "Cora" }] },
        { ...alice, endsAt: NOW + 3600 },
        { ...alice, label: "mara", own: true, endsAt: NOW + 3 * 3600, contenders: [{ identity, votes: 9, name: "Mara" }] },
        { ...dashPay, own: true, contenders: [{ identity, votes: 0, name: "Dash-Pay" }] },
      ];
    }),
    /** No open contest. */
    "names-empty": (t: ThemeName | null) => base(t, (n) => (n.names.contests = [])),
    /** No masternode whose voting key the wallet holds: browsing only. */
    "names-no-voters": (t: ThemeName | null) => base(t, (n) => (n.names.voters = [])),
    /** SPV has no masternode list yet. */
    "names-list-unavailable": (t: ThemeName | null) => base(t, (n) => (n.unavailable = "list")),
    /** Platform can't be reached. */
    "names-platform-unavailable": (t: ThemeName | null) => base(t, (n) => (n.unavailable = "platform")),
    /** a11ce's voting ends in three hours and 15 seconds: off the sheet's 30 s ticks (review n1). */
    "names-ending-odd": (t: ThemeName | null) => base(t, (n) => (contest(n, A11CE).endsAt = NOW + 3 * 3600 + 15)),
    /** a11ce's voting ends in three hours. */
    "names-ending": (t: ThemeName | null) => base(t, (n) => (contest(n, A11CE).endsAt = NOW + 3 * 3600)),
    /** a11ce's voting ended ten minutes ago by the app's clock. The engine lists only contests ending
     * after its read, so this is the state between that read and the next one (D7). */
    "names-ended": (t: ThemeName | null) => base(t, (n) => (contest(n, A11CE).endsAt = NOW - 600)),
    /** a11ce has a full first page of contenders: later ones may exist (MG-07 D9). */
    "names-partial": (t: ThemeName | null) => base(t, (n) => (contest(n, A11CE).contendersComplete = false)),
    /** The regular masternode's vote goes out with no answer (it did land); the banned one isn't in
     * Platform's list yet. */
    "names-vote-mixed": (t: ThemeName | null) =>
      base(t, (n) => {
        n.refuse = {
          [VOTER_A]: "unconfirmed",
          [VOTER_C]: "masternode_not_found",
        };
        n.unconfirmedLands = true;
      }),
    /** The regular masternode's vote goes out with no answer and never lands: Check again reads it unchanged. */
    "names-still-unconfirmed": (t: ThemeName | null) => base(t, (n) => (n.refuse = { [VOTER_A]: "unconfirmed" })),
    /** The regular masternode's vote goes out with no answer, then Platform goes down: Check again fails. */
    "names-check-fails": (t: ThemeName | null) =>
      base(t, (n) => {
        n.refuse = { [VOTER_A]: "unconfirmed" };
        n.downAfterVote = true;
      }),
    /** The wallet's masternode rows hold two of the voters: the regular one labelled "Home node", the
     * evonode without a label (MG-09 F3); the banned one is no row. */
    "names-labelled": (t: ThemeName | null) => {
      const w = base(t);
      const [home, , club] = w.masternodes.rows;
      // Only the name, service and kind are this fixture's: the voters own no payouts.
      const own = { payouts30d: 0, payoutsIncomplete: false, lastPayout: null };
      w.masternodes.rows.push({ ...home, ...own, proTxHash: VOTER_A }, { ...club, ...own, proTxHash: VOTER_B });
      return w;
    },
    /** A watch-only wallet browses. */
    "names-watch-only": (t: ThemeName | null) => {
      const w = base(t);
      w.wallets[0].summary = { ...w.wallets[0].summary, watchOnly: true };
      return w;
    },
    /** A 63-character unhyphenated contender spelling with unanimous votes from every voter (issue 597). */
    "names-long-contender": (t: ThemeName | null) =>
      base(t, (n) => {
        const first = n.names.contests[0];
        first.label = LONG_CONTEST_LABEL;
        first.contenders[0].name = LONG_CONTEST_LABEL;
        for (const v of n.names.voters) {
          v.current = [{ label: LONG_CONTEST_LABEL, choice: { kind: "towardsIdentity", identity: ID_1 }, votesUsed: 1 }];
        }
      }),
    /** 36 open contests served in 3 pages of 16: br-matching names span all three pages, plus a voter
     * choice on page 3, to verify scroll-to-load and cross-page search. */
    "names-paginated": (t: ThemeName | null) => base(t, paginatedNames),
    /** Same 3-page list, but the first next-page request fails once and recovers on Try again. */
    "names-page-fails": (t: ThemeName | null) =>
      base(t, (n) => {
        paginatedNames(n);
        n.failNextPageOnce = true;
      }),
  };
}

const PAGINATED_NAMES: readonly [string, string][] = [
  ["a11ce", "Alice"], ["abraham", "Abraham"], ["char11e", "Charlie"], ["dav1d", "David"],
  ["emma", "Emma"], ["br0wn", "Brown"], ["frank", "Frank"], ["grace", "Grace"],
  ["br0", "Bro"], ["henry", "Henry"], ["1saac", "Isaac"], ["ju11a", "Julia"],
  ["kev1n", "Kevin"], ["1aura", "Laura"], ["mas0n", "Mason"], ["dash-pay", "Dash-Pay"],
  ["n0ah", "Noah"], ["br0ker", "Broker"], ["011ve", "Olive"], ["pau1", "Paul"],
  ["qu1nn", "Quinn"], ["brad", "Brad"], ["rache1", "Rachel"], ["sam", "Sam"],
  ["bryan", "Bryan"], ["t1na", "Tina"], ["uma", "Uma"], ["v1ct0r", "Victor"],
  ["wendy", "Wendy"], ["xav1er", "Xavier"], ["yara", "Yara"], ["zane", "Zane"],
  ["bruce", "Bruce"], ["brand0n", "Brandon"], ["br1an", "Brian"], ["br1anfreeman", "BrianFreeman"],
];

function paginatedNames(n: NamesWorld) {
  n.pageSize = 16;
  n.names.contests = PAGINATED_NAMES.map(([label, spelling], i) => ({
    label,
    endsAt: NOW + (i + 2) * 3600 * 6,
    own: false,
    contenders: [{ identity: ID_1, votes: 30 + (i % 7), name: spelling }],
    lockVotes: 2,
    abstainVotes: 0,
    contendersComplete: true,
  }));
  const voterA = n.names.voters.find((v) => v.proTxHash === VOTER_A);
  if (voterA) {
    voterA.current.push({
      label: "br1an",
      choice: { kind: "towardsIdentity", identity: ID_1 },
      votesUsed: 1,
    });
  }
}
