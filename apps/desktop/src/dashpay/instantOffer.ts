// The instant username's offer while the own contest is open (DASHPAY F5; DP1-09 D4 reversed,
// DP1-10 D13): its copy, how long a vote runs, what became of a temporary name a registration
// asked for, and what the voting card and the request's details offer. Imports nothing of
// status.ts or registration.ts, which import it. The form's checks are instantName.ts.

import type { IdentitySummary, NameAvailability, NetworkKind, RegistrationStatus } from "../api/generated/types";
import { spanLong } from "../governance/model";
import { messageTable, t } from "../i18n";

/** `table` with `rest`'s members, its getters kept (status.ts's `withTable`, which imports this). */
const withTable = <A extends object, B extends object>(table: A, rest: B): A & B => Object.defineProperties(rest, Object.getOwnPropertyDescriptors(table)) as A & B;

export const INSTANT_COPY = withTable(messageTable("dashpay.instant", ["title", "create", "decline", "contested", "same", "retry"]), {
  /** The offer's body, a paragraph each; `duration` how long the vote runs, `null` while unknown. */
  offer: (requested: string, duration: string | null) => [duration === null ? VOTE_COPY.instantHint(requested) : t("dashpay.instant.offer", { duration }), t("dashpay.instant.offerMore")],
  explainer: (requested: string) => t("dashpay.instant.explainer", { username: requested }),
  confirm: (instant: string) => t("dashpay.instant.confirm", { username: `@${instant}` }),
  success: (instant: string, requested: string) => t("dashpay.instant.success", { instant, requested }),
  failure: (instant: string, existing = false) => t(existing ? "dashpay.instant.failureExtra" : "dashpay.instant.failure", { username: instant }),
});

export const VOTE_COPY = withTable(messageTable("dashpay.vote", ["instantAction", "instantShort", "topUp"]), {
  instantHint: (requested: string) => t("dashpay.vote.instantHint", { requested }),
  wonMain: (username: string, instant: string) => t("dashpay.vote.wonMain", { username, instant }),
});

/** dpp's `convert_to_homograph_safe_chars`: lower case, `o` → `0`, `i` and `l` → `1`. */
export const homographSafe = (label: string) => label.toLowerCase().replace(/o/g, "0").replace(/[il]/g, "1");

// ---------------------------------------------------------------------------------------------
// How long a vote runs

/** Platform's contested-name vote poll, per network (rs-platform-version
 * `dpp_versions/dpp_voting_versions/v2.rs` lines 4-5 at PastaPastaPasta/platform c5917e6bd5, the
 * engine's pin): two weeks on mainnet, 90 minutes on every other network (rs-drive
 * `insert_contested/add_contested_document_for_contract_operations/v0/mod.rs` 55-68). */
export const VOTE_POLL_MS: Readonly<Partial<Record<NetworkKind, number>>> = {
  mainnet: 1_209_600_000,
  testnet: 5_400_000,
  devnet: 5_400_000,
  regtest: 5_400_000,
};

const WEEK_SECS = 7 * 86_400;

/** The vote's length in words from the engine's `ms` (the network's vote poll duration), falling
 * back to the renderer's table when `ms` is absent, then to "about two weeks": whole weeks as
 * weeks, else days, hours, minutes. */
export function voteDuration(network: NetworkKind, ms?: number | null): string {
  const resolved = ms ?? VOTE_POLL_MS[network];
  if (resolved === undefined) return t("dashpay.instant.aboutTwoWeeks");
  const secs = resolved / 1000;
  if (secs % WEEK_SECS === 0) return t("dashpay.instant.weeks", { count: secs / WEEK_SECS });
  return spanLong(secs);
}

/** For how much of a vote before its end nobody new gets in (rs-platform-version `VotingValidationVersions`: a mainnet vote
 * takes contenders for its first week, any other network's for its first 45 minutes), and how much earlier still the
 * engine takes no payment for one (names.rs `JOIN_MARGIN_MAINNET`, `JOIN_MARGIN_TEST`), in seconds. */
const closesBefore = (network: NetworkKind) => (network === "mainnet" ? WEEK_SECS + 3_600 : 45 * 60 + 600);

/** Calls `reread` once the open vote `availability` tells of should have closed: the engine's next answer decides. An answer
 * that came after that time was asked for before it, or the vote is the wallet's own, which stays open to it: read again
 * once, `late` holding the names and ends of the votes that were (`name`: this one's). Nothing for a vote with no known end. Returns the cancel. */
export function rereadAtClose(network: NetworkKind, name: string, availability: NameAvailability | undefined, reread: () => void, late: Set<string>, now = Date.now()): (() => void) | undefined {
  if (availability?.kind !== "contestOpen" || !availability.joinable || availability.endsAt === null) return undefined;
  const wait = (availability.endsAt - closesBefore(network) + 1) * 1000 - now;
  if (wait <= 0) {
    const vote = `${availability.endsAt} ${name}`;
    if (!late.has(vote)) {
      late.add(vote);
      reread();
    }
    return undefined;
  }
  // A timer holds 31 bits of milliseconds; a vote left open for good has no close to wait for.
  if (wait > 0x7fff_ffff) return undefined;
  const timer = setTimeout(reread, wait);
  return () => clearTimeout(timer);
}

/** How long the vote on a name runs from now: a whole vote for one nobody asked for yet, an open
 * contest's time left; `null` when that is not known, or when nobody new gets in. */
export function voteLeft(network: NetworkKind, availability: NameAvailability | undefined, now = Date.now() / 1000): string | null {
  if (availability?.kind === "available") return voteDuration(network, availability.votePollMs);
  if (availability?.kind === "contestOpen" && availability.joinable && availability.endsAt !== null && availability.endsAt > now) return spanLong(availability.endsAt - now);
  return null;
}

// ---------------------------------------------------------------------------------------------
// What became of a registration's temporary name

/** A names read: when it started (ms) and what it said, or `undefined` while none answered or the
 * last one failed. */
export interface NamesRead {
  startedAt: number;
  identities: IdentitySummary[];
  /** DPNS's answer for the temporary label, asked once the identities lack it: the engine hides a
   * label whose write may still be in flight, so only Platform can say it is not the identity's. */
  temporary?: NameAvailability;
}

/** `owned`: a names read says the identity owns the temporary name; `failed`: a read started
 * after the row last changed (so after it reached Contested, which is after the temporary name's
 * write) says it does not, and DPNS says the label is free or another identity's; `null`: nothing
 * asked for, or no such read yet. A read in flight, one
 * started before the row's change, a failed one, or one whose names are not settled says nothing. */
export type TemporaryOutcome = "owned" | "failed" | null;

export function temporaryOutcome(row: RegistrationStatus | undefined, read: NamesRead | undefined): TemporaryOutcome {
  if (!row?.temporaryLabel || !row.identity || (row.phase !== "contested" && row.phase !== "done")) return null;
  const names = namesOutcome(row, read);
  if (row.temporaryNameOutcome === "registered" || names === "owned") {
    return read?.temporary?.kind === "taken" && read.temporary.owner === row.identity ? "owned" : null;
  }
  if (row.temporaryNameOutcome !== undefined) return "failed";
  if (names !== "failed") return names;
  // The names lack it: failed only once DPNS says the label is free or another identity's.
  const t = read?.temporary;
  return t?.kind === "available" || (t?.kind === "taken" && t.owner !== null && t.owner !== row?.identity) ? "failed" : null;
}

/** Check current ownership before showing a cached name, and after a fresh read that lacks it. */
export function needsTemporaryLookup(row: RegistrationStatus | undefined, read: NamesRead | undefined): boolean {
  const names = namesOutcome(row, read);
  return row?.temporaryNameOutcome === "registered" || names === "owned" ||
    (row?.temporaryNameOutcome === undefined && names === "failed");
}

function namesOutcome(row: RegistrationStatus | undefined, read: NamesRead | undefined): TemporaryOutcome {
  const temp = row?.temporaryLabel;
  if (!row || !temp || !row.identity || (row.phase !== "contested" && row.phase !== "done")) return null;
  const summary = read?.identities.find((s) => s.identity === row.identity);
  if (!read || !summary || summary.namesUpdating || summary.namesCheck !== null) return null;
  if (summary.names.some((n) => homographSafe(n) === homographSafe(temp))) return "owned";
  // Whole seconds: the row's time is the engine's (unix seconds, rounded down).
  return Math.floor(read.startedAt / 1000) > row.updatedAt ? "failed" : null;
}

/** The row's second, once it reached its contest with a temporary name: a names read started in
 * it says nothing, so the caller reads again once it is over (`rereadAfterSecond`). */
export function rowSecond(row: RegistrationStatus | undefined): number | null {
  return row?.temporaryLabel != null && (row.phase === "contested" || row.phase === "done") &&
    (row.temporaryNameOutcome === undefined || row.temporaryNameOutcome === "registered") ? row.updatedAt : null;
}

/** Schedules one more read when the last one (started at `startedAt`, ms) began in or before
 * `second` (unix seconds): nothing else reads again once the row stops running. Returns the cancel. */
export function rereadAfterSecond(second: number | null, startedAt: number | undefined, reread: () => void): (() => void) | undefined {
  if (second === null || startedAt === undefined || Math.floor(startedAt / 1000) > second) return undefined;
  const timer = setTimeout(reread, Math.max(0, (second + 1) * 1000 - Date.now()) + 50);
  return () => clearTimeout(timer);
}

/** The registration of the contest `label` by `identity` that asked for a temporary name. */
export function contestRow(rows: RegistrationStatus[] | undefined, identity: string, label: string): RegistrationStatus | undefined {
  return rows?.findLast(
    (r) => r.identity === identity && homographSafe(r.label) === homographSafe(label) && r.temporaryLabel !== null && (r.phase === "contested" || r.phase === "done"),
  );
}

/** The Join page's gate on registering at all: a wallet that holds its keys (the status's
 * `watchOnly` reason). Never the network: registration from the Dash wallet is live on mainnet. */
export function registrationOffered(wallet: { watchOnly: boolean } | undefined): boolean {
  return wallet !== undefined && !wallet.watchOnly;
}

export interface AskedTemporary {
  label: string;
  outcome: TemporaryOutcome;
  recorded?: boolean;
}

/** What the voting card and the request's details offer while the own contest is open. */
export interface InstantInputs {
  /** DashPay registration is offered for this wallet: it holds its keys (the Join page's gate). */
  offered: boolean;
  /** Credits a plain name costs (`grant_request(registerName)`), `null` while unknown. */
  nameCredits: string | null;
  /** The temporary name the contest's registration asked for, and what became of it; `undefined`
   * while the registrations are not read (nothing is offered until they are). */
  asked: AskedTemporary | null | undefined;
}

export function canShowName(name: string, instant: Pick<InstantInputs, "asked"> | undefined): boolean {
  if (!instant) return true;
  const asked = instant.asked;
  return asked === null || (asked !== undefined && (asked.outcome === "owned" || homographSafe(asked.label) !== homographSafe(name)));
}

/** `name` as My Profile shows it: `null` while the wallet's own open contest hides it. */
export const shownName = (name: string | null | undefined, instant: Pick<InstantInputs, "asked"> | undefined): string | null =>
  name && canShowName(name, instant) ? name : null;

export function temporaryForDisplay(candidate: string | null, instant: InstantInputs | undefined): string | null {
  if (instant?.asked?.outcome === "owned") return instant.asked.label;
  return candidate && canShowName(candidate, instant) ? candidate : null;
}

/** The name the identity goes by while a vote runs: its main name, which may be another than the
 * temporary one it registered for this or an earlier vote; the temporary one while no main name shows. */
export function nameDuringVote(mainName: string | null, temporaryName: string | null, instant: InstantInputs | undefined): string | null {
  return shownName(mainName, instant) ?? temporaryForDisplay(temporaryName, instant);
}

/** The card's instant offer for an open contest whose identity holds no other name. */
export type InstantOffer =
  /** Offer it: "Create instant username". */
  | { kind: "create" }
  /** The credits do not cover a name: "Top up". */
  | { kind: "short" }
  /** The registration's temporary name could not be registered: "Try again" with it, or "Top up"
   * while the credits do not cover it (`short`). */
  | { kind: "failed"; label: string; short: boolean }
  /** Nothing to offer (gated off, names unsettled, a temporary name held or not known yet). */
  | null;

export function instantOffer(main: IdentitySummary | undefined, temporary: string | null, i: InstantInputs | undefined): InstantOffer {
  if (!i?.offered || !main || temporary || i.asked === undefined) return null;
  if (!i.asked?.recorded && (main.namesUpdating || main.namesCheck !== null)) return null;
  const short = i.nameCredits !== null && main.balance !== null && BigInt(main.balance) < BigInt(i.nameCredits);
  if (i.asked) return i.asked.outcome === "failed" ? { kind: "failed", label: i.asked.label, short } : null;
  return short ? { kind: "short" } : { kind: "create" };
}
