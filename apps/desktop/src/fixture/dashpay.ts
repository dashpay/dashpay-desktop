// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// DashPay states for the fixture scenarios: no identity, a registration in flight, and a
// registered identity with contacts in every relation and channel state, pending requests in
// both directions, and a notification journal.

import type { TipAddresses, TipKindName, ActivityFilterName, ChannelStateName, ContactActivityItem, ContactActivityPage, ContactDetailInfo, ContactList, ContactQueryArgs, ContactSectionName, ContactSortName, ContactSummaryInfo, AvatarSourceArgs, DashPayProfile, DashPayStartupInfo, DashPayEventInfo, DashPayStatus, EventKindName, IdentitySummary, RegistrationStatus, SyncLoopStatus, SyncPassReport, AddressSync, UserHit, UserRelation } from "../api/generated/types";
import type { IdentitiesWorld } from "./identities";
import type { PlatformCreateOutcome, PlatformRegisterPlan, ShieldedCreateOutcome } from "./registration";
import type { CreditsWorld } from "./topup";
import { FIXTURE_NOW, secs } from "./wallet";

export interface DashPayWorld {
  tips?: Record<string, TipAddresses>;
  /** The kinds whose address in an own profile is not the wallet's, by identity. */
  unowned?: Record<string, TipKindName[]>;
  platformTipIndex?: number;
  status: DashPayStatus;
  startup: DashPayStartupInfo;
  identities: IdentitySummary[];
  registrations: RegistrationStatus[];
  /** The main identity's contacts, every relation but `stranger` and `isSelf`. */
  contacts: ContactDetailInfo[];
  /** The owner each username last looked up was found with (`payment_words.rs` `ProvedNames`). */
  provedNames?: Record<string, string>;
  /** What `search_users` / `resolve_user` find: the contacts plus a stranger and the wallet's own name. */
  directory: UserHit[];
  /** Each contact's requests by contact id: their Platform `$createdAt` in ms, theirs to the
   * main identity and its own to them (the engine's journal `ref` of a request, journal.rs). */
  requestTimes: Record<string, RequestTimes>;
  /** The `dp_events` journal of the wallet's identities, oldest first: the bell's rows. */
  journal: JournalRow[];
  /** A sync pass holds the wallet's state: `dashpay_contacts` answers the last snapshot with
   * `updating`, or empty sections if none was read yet (m4 §2.4 item 37). */
  contactsUpdating: false | "snapshot" | "noSnapshot";
  /** User lookups fail as with DAPI unreachable (`platform.unavailable`): `search_users`,
   * `resolve_user`, `verify_scanned` and a stranger's `eligibility`. */
  searchOffline: boolean;
  /** Voted names (`homographSafe`) whose vote has closed since: nobody new gets in. */
  closedVotes?: string[];
  /** Voted names (`homographSafe`) the network blocked since. */
  blockedNames?: string[];
  /** Voted names (`homographSafe`) another identity asked for, and when (UNIX s) the wallet stops taking them on: their
   * vote ends as much later as the engine's margin and Platform's rule put it (`voteClosesAt`). */
  openVotes?: Record<string, number>;
  /** `contact_activity`'s payments by contact id, in any order (DP2-09). */
  activity: Record<string, ContactActivityItem[]>;
  /** Users on the network whose identity has no DashPay keys: `eligibility` answers
   * `contactCannotReceive` (DP2-08). */
  cannotReceive: string[];
  /** Senders whose waiting request came privately (issue 1298): `eligibility` answers
   * `privateRequest`, and an accept or a payment to them is `contact.ineligible{privateRequest}`. */
  privateRequests?: string[];
  /** The `dapk` scans `verify_scanned` kept, as the engine's `Scans` (DP2-03): spent once sent. */
  scans: FixtureScan[];
  /** Asset locks the wallet's registrations broadcast (DP1-09): a resume adds none. */
  assetLocks: number;
  /** The drafts whose run this session holds (DP1-09); a relaunch drops them. */
  runs: string[];
  /** DP5-03: the code the request to a claim's inviter is refused with for good; absent: sent. */
  requestRefusal?: string;
  /** DP1-09 D4 reversed: the next registration's temporary name is refused (registration_flow.rs
   * logs the failure and goes on to the contest). */
  temporaryRefused?: boolean;
  /** An identity made elsewhere from this phrase, which the next start finds; `unreachable`: it
   * cannot tell; `outOfReach`: it exists and is not found, said once; `notFound`: another device
   * registered it with this wallet's notes, and every start is refused (registration_look.rs). */
  elsewhere?: IdentitySummary | "unreachable" | "outOfReach" | "notFound";
  /** C-funding F3: each Platform-funded row's stored funding and plan, by draft. */
  platformPlans?: Record<string, PlatformRegisterPlan>;
  /** C-funding F10: what each next identity create from the Platform balance comes to, first
   * first; once empty, `registered`. */
  platformCreates?: PlatformCreateOutcome[];
  /** C-funding F12: what each next identity create from the Shielded balance comes to, first
   * first; once empty, `registered`. */
  shieldedCreates?: ShieldedCreateOutcome[];
  /** DP1-10: top-up locks, stuck fundings, the own contest's read; none until a handler or a
   * scenario sets it (topup.ts `creditsOf`). */
  credits?: CreditsWorld;
  /** The engine's `temporary_name` pref, where the main name is another. */
  temporaryName?: string;
  /** DP4-02: the verified thumbnails `dashpay_avatar` hands over, base64 PNG by identity; an
   * identity not here shows its initials. None unless a scenario sets them. */
  avatars?: Record<string, string>;
  /** DP4-03 D13: how many times `dashpay_avatar` was asked for each identity. */
  avatarReads?: Record<string, number>;
  /** DP4-03: Edit Profile's picture pipeline; none until a handler or a scenario sets it. */
  pictures?: FixturePictures;
  /** DP4-03: this many next profile saves fail with `platform.unavailable`. */
  profileSaveFailures?: number;
  /** DP6-01: keys, revisions, refresh failures and Find my identities' finds (identities.ts). */
  identityState?: IdentitiesWorld;
  /** DP6-03: the pass `dashpay_sync_status` reports; absent: none (the engine's `last_pass` is
   * `None` until passes report, E0-10b §7). */
  lastPass?: SyncPassReport;
  /** The wallet's last Platform-address pass; absent: done. */
  addresses?: AddressSync;
  /** The last try at the contacts' accounts got nowhere (`contactsPaused`). */
  contactsPaused?: boolean;
  /** `dashpay_sync_status` fails (the status bar's read of it). */
  syncStatusFails?: boolean;
  /** H-09: how a contact payment's `prepare` ends for a contact whose data is `unverified`, under
   * the default trust mode: the engine waits for it to verify, then refuses with
   * `platform.context_unavailable`, or `platform.trust_mismatch` when it does not match. Absent:
   * the data counts as checked and the payment goes on. */
  unverifiedPrepare?: "contextUnavailable" | "trustMismatch";
}

/** `platform_loops` as the engine lists them (runtime.rs): session-wide, running while SPV runs
 * (bringup.rs starts them after every wallet's bring-up), DashPay last run 5 s before FIXTURE_NOW
 * (every 15 s with a window visible), the contest watch every 10 minutes (DASHPAY §3.2); stopped,
 * the last runs stay. Every scenario's loops have run once, even one whose bring-up did not run
 * (`dashpay-not-started`): the card reads the loops apart from the outcome. */
export function fixtureLoops(running: boolean): SyncLoopStatus[] {
  const now = secs(FIXTURE_NOW);
  const loop = (syncLoop: SyncLoopStatus["syncLoop"], every: number, ago: number): SyncLoopStatus => ({
    syncLoop,
    running,
    lastRunAt: now - ago,
    nextRunAt: running ? now - ago + every : null,
  });
  return [loop("identitySync", 60, 40), loop("dashPaySync", 15, 5), loop("dpnsSync", 600, 120), loop("platformAddressSync", 60, 30)];
}

/** Whether an upload host is configured, the candidates `dashpay_prepare_avatar` made, and every
 * source it was given (a file's with its crop), oldest first. */
export interface FixturePictures {
  upload: boolean;
  candidates: { id: string; url: string | null; png: string; hash: string; fingerprint: string }[];
  prepares: AvatarSourceArgs[];
}

/** A kept `dapk` scan: its id, whom it reaches, and when it expires (UNIX seconds). */
export interface FixtureScan {
  id: string;
  recipient: string;
  expiresAt: number;
  spent: boolean;
}

/** How the main identity relates to `id` now (the engine's `relation`, computed per call): itself,
 * its contacts' relation, else a stranger. */
export function relationOf(d: DashPayWorld, id: string): UserRelation {
  const main = d.identities.find((i) => i.isMain)?.identity;
  if (id === main) return "isSelf";
  return d.contacts.find((c) => c.summary.contact === id)?.summary.relation ?? "stranger";
}

/** Items one `contact_activity` page holds (DP3-02 D8). */
export const ACTIVITY_PAGE = 50;

/** `DashPay::contact_activity` over `items`: filtered, unmined first, then newest first, ties by
 * txid (DP3-02 D9), 50 per page. The fixture's cursor is `a:<filter>:<offset>`; one of another
 * filter, or one it did not issue, is `invalid_argument` as the engine's tagged cursor is. */
export function activityPage(items: ContactActivityItem[], cursor: string | null, filter: ActivityFilterName, contact: string): ContactActivityPage {
  let offset = 0;
  // Bound to its contact and filter, as the engine's cursor is to its query.
  if (cursor !== null) {
    const m = /^a:(\w+):(all|sent|received):(\d+)$/.exec(cursor);
    if (!m || m[1] !== contact || m[2] !== filter) throw new Error("cursor");
    offset = Number(m[3]);
  }
  const unmined = (i: ContactActivityItem) => (i.height === null ? 1 : 0);
  const rows = items
    .filter((i) => filter === "all" || i.direction === filter)
    .sort((a, b) => unmined(b) - unmined(a) || (b.timestamp ?? 0) - (a.timestamp ?? 0) || (a.txid < b.txid ? -1 : a.txid > b.txid ? 1 : 0));
  const page = rows.slice(offset, offset + ACTIVITY_PAGE);
  const next = offset + page.length;
  return { items: page, nextCursor: next < rows.length ? `a:${contact}:${filter}:${next}` : null };
}

/** A journal row as dw-appdb stores it: the kind's journal name, `""` for no contact or reference,
 * and a name kind's reference with its `@<stamp>`. */
export interface JournalRow {
  id: number;
  identity: string;
  kind: JournalKind;
  contact: string;
  ref: string;
  at: number;
  readAt: number | null;
}

/** The journal's kind names and dw-app's `EventKindName` for each (vectors/notifications.json `kinds`). */
export const JOURNAL_KINDS = {
  username_registered: "usernameRegistered",
  contest_won: "contestWon",
  contest_lost: "contestLost",
  contest_locked: "contestLocked",
  request_received: "requestReceived",
  request_accepted: "requestAccepted",
  contact_established: "contactEstablished",
  payment_received: "paymentReceived",
} as const satisfies Record<string, EventKindName>;
export type JournalKind = keyof typeof JOURNAL_KINDS;

/** The event a row shows (notifications.rs `DashPayEvent::journaled`): no empty contact or
 * reference, and a name kind's label without its `@<stamp>`. */
export function eventOf(row: JournalRow): DashPayEventInfo {
  const named = row.kind === "username_registered" || row.kind.startsWith("contest_");
  const reference = named ? row.ref.split("@")[0] : row.ref;
  return {
    id: row.id,
    kind: JOURNAL_KINDS[row.kind],
    contact: row.contact || null,
    reference: reference || null,
    at: row.at,
    readAt: row.readAt,
  };
}

export interface RequestTimes {
  incoming: number | null;
  outgoing: number | null;
}

/** The engine's `main_username`: the main identity's main name, none while its names update. */
export function mainUsername(d: DashPayWorld): string | null {
  const main = d.identities.find((i) => i.isMain);
  return main && !main.namesUpdating ? main.mainName : null;
}

/** dpp's `convert_to_homograph_safe_chars`. */
const homograph = (label: string) => label.toLowerCase().replace(/o/g, "0").replace(/[il]/g, "1");
/** dpp's `is_contested_username`. */
const contested = (label: string) => /^[a-z01-]{3,19}$/.test(homograph(label));

/** The names `identity` holds in the directory, first by normalized label (contact_names.rs). */
export function namesOf(d: Pick<DashPayWorld, "directory">, identity: string): string[] {
  const names = d.directory.filter((u) => u.identity === identity).map((u) => u.username);
  return names.sort((a, b) => (homograph(a) < homograph(b) ? -1 : homograph(a) > homograph(b) ? 1 : 0));
}

/** contact_names.rs `pick`: of `names` (first by normalized label), with `chosen` among them a
 * contested one, the chosen one first, else the chosen one; otherwise the first. */
export function pickName(names: string[], chosen: string | null): string | null {
  const named = chosen === null ? undefined : names.find((n) => homograph(n) === homograph(chosen.replace(/\.dash$/i, "")));
  if (named === undefined) return names[0] ?? null;
  return contested(named) ? named : (names.find(contested) ?? named);
}

/** Base58 identity ids: 32 bytes, 43 or 44 characters as Platform prints them. */
export const IDENTITY = {
  alice: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF",
  bob: "8GopLQQPjKr2gXjNEt9G8k2PzRZrdbBqQBNTCXV2DYiN",
  carol: "C3qVgrSTrGhfLD6qCZCa4Wm8CXYRUcuRHYiyYGNCqknj",
  dave: "DpPxRMjXzAv1hJDCFnRWGDSEZtqVvtxRrD9AAbGvVdsY",
  erin: "EZB2GDXKt8nP4ijLXAoMSYGXH3ixMiRDFyApvzqPnDPZ",
  frank: "FjhP3PdtkjBY9wzaLNVTmJD6fUjSHH8bFRxZVoSWkLrJ",
  grace: "GrAC3eQhZmKGwKu4R7PDuBkaxWDcXuspNwGM8RHm9ZsZ",
  heidi: "H31dSvQyJfALgo7SoD9w4uU2vYFXR3BpbYXr7FFTH2pa",
  ivan: "1vANuoMbBJYGLx5tPxaaLSXmVSA7oHzJJvWmrHMKtpH",
  judy: "JudyGQjdXR1xmWvHFS3K8fQ5Jmpw3T6YVY6HAYtnBpW",
  mallory: "MALLoRyCRFtBn7r9fqD4ZcVaxu3Rx1oEkJ38EN6Hbnm",
  marta: "MarTAqWv7S2SaNpCGs4oQ9tHUUMbSh8nVyYLLmwfE3W",
  mateo: "MaTEo9hZ4xT1QpfR8d6yNKzVWbg5sJ3CcL2nYmUaHr7",
  maxine: "MaXiNe4bF6tR2eWq8zH1nJd9kL3mP5sV7xC2yG4uA6B",
  mayumi: "MaYuMi8pK2wE5rT7yU9iQ1pA3sD6fG8hJ2kL4zX6cVb",
  two34: "Two34NHx4weTZnXxzsFHPQYgy5HURfk2RrRjJpKo2iR",
  two345: "Two345L88moeppLGLFUwBgvqU1KvFeQiiz6gDLrf1sP",
  two34long: "Two34Longyz679ndwAo4L5XiS85B444Ssmp5RKRTpCZ",
  /** A stranger who holds three names, none contested. */
  xander: "BvCmc5EHHnjahkzePHmTzYoajWxL2eL8iD4GdWR4TjVb",
  /** A stranger who holds three names, one of them contested. */
  quinn: "6N1SkB5UqJqTSoToBaB4n4dyW1q5HB78YPQhhB4EHnhn",
} as const;

/** Users on the network with no relation to the wallet (`search_users`' strangers besides Mallory). */
const STRANGERS: Pick<UserHit, "identity" | "username" | "displayName" | "unverified">[] = [
  { identity: IDENTITY.marta, username: "marta", displayName: "Marta", unverified: false },
  { identity: IDENTITY.mateo, username: "mateo", displayName: null, unverified: true },
  { identity: IDENTITY.maxine, username: "maxine", displayName: "Maxine", unverified: false },
  { identity: IDENTITY.mayumi, username: "mayumi", displayName: "Mayumi", unverified: false },
  // Numeric usernames no contact's name holds: the Contacts search's network-only result.
  { identity: IDENTITY.two34, username: "234", displayName: null, unverified: false },
  { identity: IDENTITY.two345, username: "2345", displayName: "Priya Nair", unverified: false },
  { identity: IDENTITY.two34long, username: "23456789876543234567", displayName: "Tom Ruiz", unverified: false },
];

const at = (daysAgo: number, hours = 0) => secs(FIXTURE_NOW) - daysAgo * 86_400 - hours * 3_600;

/** Strangers who hold several names: each name is its own search hit. */
const MULTI_NAMED: Pick<UserHit, "identity" | "username" | "displayName" | "unverified">[] = [
  ...["xk-traveler-69", "98765432123456789876", "zz-quiet-88"].map((username) => ({ identity: IDENTITY.xander, username, displayName: null, unverified: false })),
  ...["xo-lane-42", "2222-xo-lane", "quill"].map((username) => ({ identity: IDENTITY.quinn, username, displayName: null, unverified: false })),
];

const profile = (displayName: string | null, message: string | null = null): DashPayProfile => ({
  displayName,
  publicMessage: message,
  avatarUrl: null,
  avatarHash: null,
  avatarFingerprint: null,
  updatedAt: at(30),
});

interface ContactSpec {
  name: keyof typeof IDENTITY;
  displayName: string | null;
  relation: Exclude<UserRelation, "stranger" | "isSelf">;
  channel: ChannelStateName;
  since: number | null;
  lastActivityAt?: number | null;
  alias?: string | null;
  note?: string | null;
  hidden?: boolean;
  paymentLockTxid?: string;
}

/** Every relation and every channel state at least once. */
const CONTACTS: ContactSpec[] = [
  { name: "bob", displayName: "Bob Builder", relation: "contact", channel: "ready", since: at(40), lastActivityAt: at(1, 3) },
  { name: "carol", displayName: "Carol", relation: "contact", channel: "setupPending", since: at(2) },
  {
    name: "dave",
    displayName: null,
    relation: "contact",
    channel: "broken",
    since: at(90),
    lastActivityAt: at(12),
    paymentLockTxid: "d4".repeat(32),
  },
  { name: "erin", displayName: "Erin", relation: "contact", channel: "notEstablished", since: at(5) },
  { name: "frank", displayName: "Frank", relation: "pendingOutgoing", channel: "notEstablished", since: null },
  { name: "grace", displayName: "Grace Hopper", relation: "pendingIncoming", channel: "notEstablished", since: null },
  // An hour after Grace's: requests are newest first, which no sort's order gives (DP2-07).
  { name: "heidi", displayName: null, relation: "pendingIncoming", channel: "notEstablished", since: at(0, 1) },
  { name: "ivan", displayName: "Ivan", relation: "ignored", channel: "notEstablished", since: null },
  {
    name: "judy",
    displayName: "Judy",
    relation: "contact",
    channel: "ready",
    since: at(200),
    lastActivityAt: at(60),
    alias: "Judy (work)",
    note: "Pays the invoices",
    hidden: true,
  },
];

function contact(spec: ContactSpec, unverified: boolean): ContactDetailInfo {
  const incoming = spec.relation === "pendingIncoming";
  const outgoing = spec.relation === "pendingOutgoing";
  // A request rests on its own time (m4 §2.4 `since`).
  const since = spec.since ?? (incoming ? at(0, 2) : outgoing ? at(1) : null);
  // The engine's `paid.max(since)`: the last payment, else the contact's own time.
  const paid = spec.lastActivityAt ?? null;
  const lastActivityAt = paid === null || (since !== null && since > paid) ? since : paid;
  return {
    summary: {
      contact: IDENTITY[spec.name],
      username: spec.name,
      displayName: spec.displayName,
      alias: spec.alias ?? null,
      relation: spec.relation,
      hidden: spec.hidden ?? false,
      channel: spec.channel,
      since,
      lastActivityAt,
      unverified,
    },
    profile: spec.displayName ? profile(spec.displayName) : null,
    privateDetails: { alias: spec.alias ?? null, note: spec.note ?? null, hidden: spec.hidden ?? false },
    publishState: spec.alias || spec.note ? "published" : "local",
    requestSentAt: incoming ? null : since,
    requestReceivedAt: outgoing ? null : since,
    paymentLock: spec.paymentLockTxid ? { txid: spec.paymentLockTxid, since: at(0, 5), source: "core", reference: spec.paymentLockTxid } : null,
    usernames: [spec.name],
  };
}

/** A request's `$createdAt` (ms) in the second its contact shows, with a millisecond part. */
const ms = (at: number | null, i: number) => (at === null ? null : at * 1000 + ((i * 137 + 41) % 1000));

function requestTimes(c: ContactDetailInfo, i: number): RequestTimes {
  return { incoming: ms(c.requestReceivedAt, i), outgoing: ms(c.requestSentAt, i + 3) };
}

/** The section `dashpay_contacts` lists a contact in. */
export function sectionOf(c: ContactDetailInfo): ContactSectionName {
  const { relation, hidden } = c.summary;
  if (relation === "pendingIncoming") return "requests";
  if (relation === "pendingOutgoing") return "pending";
  return hidden || relation === "ignored" ? "hidden" : "contacts";
}

const SECTIONS: ContactSectionName[] = ["requests", "contacts", "pending", "hidden"];

const fold = (s: string | null) => (s?.trim() ? s.trim().toLowerCase() : null);
const byId = (a: ContactSummaryInfo, b: ContactSummaryInfo) => (a.contact < b.contact ? -1 : a.contact > b.contact ? 1 : 0);
/** Newest first, unknown times last, ties by id. */
const newest = (t: (c: ContactSummaryInfo) => number | null) => (a: ContactSummaryInfo, b: ContactSummaryInfo) =>
  (t(b) ?? -Infinity) - (t(a) ?? -Infinity) || byId(a, b);
/** Ascending by a case-folded key, `null` keys last, ties by id. */
const ascending = (k: (c: ContactSummaryInfo) => string | null) => (a: ContactSummaryInfo, b: ContactSummaryInfo) => {
  const x = k(a);
  const y = k(b);
  if (x === y) return byId(a, b);
  if (x === null || y === null) return x === null ? 1 : -1;
  return x < y ? -1 : 1;
};

/** The engine's orders (m4 §2.4 `contacts`): Contacts and Hidden follow `sort`, Requests and
 * Pending are newest first whatever it is. */
const ORDERS: Record<ContactSortName, (a: ContactSummaryInfo, b: ContactSummaryInfo) => number> = {
  displayName: ascending((c) => fold(c.alias) ?? fold(c.displayName) ?? fold(c.username) ?? c.contact.toLowerCase()),
  username: ascending((c) => fold(c.username)),
  dateAdded: newest((c) => c.since),
  lastActivity: newest((c) => c.lastActivityAt),
};

/** `text` as the engine matches it: username, display name or alias, case-insensitively, or from
 * four characters the start of the identity id. */
function matches(c: ContactSummaryInfo, text: string): boolean {
  const t = text.toLowerCase();
  return [c.username, c.displayName, c.alias].some((v) => v?.toLowerCase().includes(t.replace(/^@/, ""))) || (text.length >= 4 && c.contact.startsWith(text));
}

/** What `dashpay_contacts` answers: the sections asked for (empty = all; each once, in the query's
 * order), filtered and sorted as the engine does. While a sync pass holds the state and no
 * snapshot was read yet, empty sections with `updating`. */
export function contactList(d: DashPayWorld, query: ContactQueryArgs): ContactList {
  const asked = query.sections.length ? query.sections.filter((s, i) => query.sections.indexOf(s) === i) : SECTIONS;
  const text = query.text?.trim() ?? "";
  const rows = d.contactsUpdating === "noSnapshot" ? [] : d.contacts.filter((c) => !text || matches(c.summary, text));
  return {
    sections: asked.map((section) => ({
      section,
      contacts: rows
        .filter((c) => sectionOf(c) === section)
        .map((c) => c.summary)
        .sort(section === "contacts" || section === "hidden" ? ORDERS[query.sort] : newest((c) => c.since)),
    })),
    updating: d.contactsUpdating !== false,
  };
}

function aliceIdentity(): IdentitySummary {
  return {
    identity: IDENTITY.alice,
    index: 0,
    names: ["alice"],
    mainName: "alice",
    namesUpdating: false,
    namesCheck: null,
    isMain: true,
    balance: "184500000000",
    // Refreshed a minute before FIXTURE_NOW, so not stale (the engine's ten minutes); far above
    // the cost table's low threshold (ten of its dearest action), so `ok`.
    balanceAsOf: FIXTURE_NOW.getTime() - 60_000,
    balanceStale: false,
    hasDashpayKeys: true,
    profile: profile("Alice Liddell", "Down the rabbit hole"),
    unverified: false,
    creditLevel: "ok",
  };
}

const startup = (s: DashPayStartupInfo["startup"], identity: string | null): DashPayStartupInfo => ({
  startup: s,
  readOnly: false,
  identity,
  contactAccountsPending: 0,
  identityScanIncomplete: false,
  finishedAt: at(0, 1),
});

export function noIdentity(): DashPayWorld {
  return {
    status: { kind: "noIdentity", reason: null },
    startup: startup("noIdentity", null),
    identities: [],
    registrations: [],
    contacts: [],
    directory: [],
    requestTimes: {},
    journal: [],
    contactsUpdating: false,
    searchOffline: false,
    activity: {},
    cannotReceive: [],
    scans: [],
    assetLocks: 0,
    runs: [],
  };
}

/** "alice"'s finished registration of the contested "alice" that asked for the temporary `temp`
 * beside it (DP1-09 D4 reversed); it last changed an hour before FIXTURE_NOW. */
export function contestedRow(temp: string): RegistrationStatus {
  return {
    draft: "reg-1",
    phase: "done",
    label: "alice",
    temporaryLabel: temp,
    identity: IDENTITY.alice,
    txid: "f0".repeat(32),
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
    createdAt: at(0, 2),
    updatedAt: at(0, 1),
  };
}

/** A registration of "alice" funded and waiting for its InstantSend lock. */
export function registering(): DashPayWorld {
  return {
    ...noIdentity(),
    status: { kind: "registering", draft: "reg-1" },
    assetLocks: 1,
    runs: ["reg-1"],
    registrations: [
      {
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
        createdAt: at(0, 1),
        updatedAt: at(0, 0),
      },
    ],
  };
}

/** Alice's bell: her name, a lost contest, each contact's accept as the contacts show it, the
 * requests waiting, and payments; what came before the last day is read. */
function journal(contacts: ContactDetailInfo[], times: Record<string, RequestTimes>): JournalRow[] {
  type Seed = Omit<JournalRow, "id" | "identity">;
  const seeds: Seed[] = [
    { kind: "username_registered", contact: "", ref: `alice@${at(120)}`, at: at(120), readAt: at(119) },
    { kind: "contest_lost", contact: "", ref: `al@${at(118)}`, at: at(118), readAt: at(117) },
  ];
  for (const c of contacts) {
    const id = c.summary.contact;
    const { incoming, outgoing } = times[id];
    const seen = (t: number) => (t < at(1) ? t + 600 : null);
    const { relation } = c.summary;
    if (relation === "contact" && c.requestReceivedAt !== null && incoming !== null) {
      // Theirs came first: our accept made the contact. Ours first: theirs accepted it.
      const ours = outgoing !== null && outgoing < incoming;
      const t = c.requestReceivedAt;
      seeds.push(
        ours
          ? { kind: "request_accepted", contact: id, ref: String(incoming), at: t, readAt: seen(t) }
          : { kind: "contact_established", contact: id, ref: String(outgoing ?? incoming), at: t, readAt: seen(t) },
      );
    }
    if (relation === "pendingIncoming" && incoming !== null) {
      seeds.push({ kind: "request_received", contact: id, ref: String(incoming), at: Math.floor(incoming / 1000), readAt: null });
    }
  }
  seeds.push(
    { kind: "payment_received", contact: IDENTITY.bob, ref: "b0".repeat(32), at: at(1, 3), readAt: null },
    { kind: "payment_received", contact: IDENTITY.dave, ref: "d4".repeat(32), at: at(12), readAt: at(11) },
  );
  return seeds
    .sort((a, b) => a.at - b.at)
    .map((s, i) => ({ id: i + 1, identity: IDENTITY.alice, ...s }));
}

/** A Core payment's activity item: its txid is its reference. */
export const coreActivity = (item: Omit<ContactActivityItem, "source" | "reference" | "coreTxid">): ContactActivityItem => ({
  ...item,
  source: "core",
  reference: item.txid,
  coreTxid: item.txid,
});

/** Bob's payments: the one the journal shows (`b0…`, received at(1, 3)), then 52 older ones,
 * received and sent in turn, so a page of 50 leaves more; Dave's: the payment the journal shows. */
function activity(): Record<string, ContactActivityItem[]> {
  const bob = [coreActivity({ txid: "b0".repeat(32), direction: "received", amount: 50_000_000, height: 1_000_200, timestamp: at(1, 3) })];
  for (let i = 0; i < 52; i++)
    bob.push(
      coreActivity({
        txid: (i + 1).toString(16).padStart(2, "0").repeat(32),
        direction: i % 2 ? "sent" : "received",
        amount: 1_000_000 * (i + 1),
        height: 1_000_100 - i,
        timestamp: at(2) - i * 60_480,
      }),
    );
  return {
    [IDENTITY.bob]: bob,
    [IDENTITY.dave]: [coreActivity({ txid: "d4".repeat(32), direction: "received", amount: 125_000_000, height: 999_000, timestamp: at(12) })],
  };
}

export function registered(unverifiedContact?: keyof typeof IDENTITY): DashPayWorld {
  const contacts = CONTACTS.map((spec) => contact(spec, spec.name === unverifiedContact));
  const requestTimesById = Object.fromEntries(contacts.map((c, i) => [c.summary.contact, requestTimes(c, i)]));
  const hit = (c: ContactDetailInfo): UserHit => ({
    identity: c.summary.contact,
    username: c.summary.username!,
    displayName: c.summary.displayName,
    avatarUrl: null,
    relation: c.summary.relation,
    unverified: c.summary.unverified,
  });
  return {
    status: { kind: "ready", main: IDENTITY.alice },
    startup: startup("ready", IDENTITY.alice),
    identities: [aliceIdentity()],
    tips: Object.fromEntries([IDENTITY.bob, IDENTITY.mallory].map(id => [id, {
      revision: "1", core: "y" + "b".repeat(33), platform: "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h",
      shielded: "tdash1z" + "p".repeat(76),
    }])),
    registrations: [],
    contacts,
    requestTimes: requestTimesById,
    journal: journal(contacts, requestTimesById),
    contactsUpdating: false,
    searchOffline: false,
    activity: activity(),
    // Mayumi registered a name but never added DashPay's keys (DP2-08 D4).
    cannotReceive: [IDENTITY.mayumi],
    scans: [],
    assetLocks: 1,
    runs: [],
    directory: [
      ...contacts.map(hit),
      { identity: IDENTITY.mallory, username: "mallory", displayName: "Mallory", avatarUrl: null, relation: "stranger", unverified: false },
      // More strangers whose names start with "ma", for the network search's "Show more" (DP2-07).
      ...STRANGERS.map((s) => ({ ...s, avatarUrl: null, relation: "stranger" as const })),
      ...MULTI_NAMED.map((s) => ({ ...s, avatarUrl: null, relation: "stranger" as const })),
      { identity: IDENTITY.alice, username: "alice", displayName: "Alice Liddell", avatarUrl: null, relation: "isSelf", unverified: false },
    ],
  };
}
