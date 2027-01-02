// The Contacts screen's view model (DASHPAY §4 `ContactsViewModel`, DP2-07): which identity's
// contacts show, how the engine's sections become the screen's groups, the names and chips of a
// row, the network search under them, the pending-setup hint and keyboard moves. Plain
// TypeScript over the generated types; the queries are in queries.ts and the screen in
// screens/contacts. Copy follows the mobile wallets (iOS ContactsScreen, Android strings-dashpay).

import type { ChannelStateName, ContactList, ContactSectionName, ContactSortName, ContactSummaryInfo, DashPayStatus, LockStateName, UserHit, UserRelation } from "../api/generated/types";
import type { Tone } from "../components/basics";
import { messageTable, t } from "../i18n";
import { hasRtl } from "../i18n/core";

/** Whose contacts the page shows (D2), or why it shows none. */
export type ContactsOwner =
  | { kind: "identity"; identity: string }
  /** No identity: Join DashPay (`reason` as the status gives it). */
  | { kind: "join"; reason: "watchOnly" | "waitingForSync" | null }
  | { kind: "registering" }
  /** DashPay has not said yet, or started without a main identity it could name. */
  | { kind: "starting" }
  /** The status (or the identities it needs) could not be read. */
  | { kind: "error" };

export function contactsOwner(status: DashPayStatus | undefined): ContactsOwner {
  switch (status?.kind) {
    case "ready":
      return { kind: "identity", identity: status.main };
    // A contested name still has its identity (U-01's sidebar rule).
    case "contestPending":
      return { kind: "identity", identity: status.identity };
    case "noIdentity":
      return { kind: "join", reason: status.reason };
    case "registering":
      return { kind: "registering" };
    // The engine reports it only while no identity is on file (BL-153 D2).
    case "startupIncomplete":
    default:
      return { kind: "starting" };
  }
}

/** Android's four orders (UsernameSortOrderBy), as the "Sort by" menu names them (AND-090). */
export const SORTS: { id: ContactSortName; readonly title: string }[] = (["displayName", "username", "dateAdded", "lastActivity"] as const).map((id) => ({
  id,
  get title() {
    return t(`contacts.sort.${id}`);
  },
}));

/** What a person is named by. */
export type Named = Pick<ContactSummaryInfo, "alias" | "displayName" | "username" | "contact">;

/** A search hit, an inviter or a payment's contact as a `Named`: the user has no alias for them here. */
export const publicly = (u: { identity: string; displayName: string | null; username: string | null }): Named => ({
  contact: u.identity,
  alias: null,
  displayName: u.displayName,
  username: u.username,
});

/** The words a name was given in: the user's alias, else the display name the person chose. */
const wordsFor = (c: Omit<Named, "contact">) => c.alias?.trim() || c.displayName?.trim() || null;

/** Who a person is: `@username`, or the shortened identity id while they have none or it is not
 * known yet. Only a username is written with an `@` (the engine takes it off a display name). */
const handle = (c: Pick<Named, "username" | "contact">) => (c.username?.trim() ? `@${c.username.trim()}` : shortId(c.contact));

/** The name a row shows: the alias, the display name, else `handle` (the engine's `DisplayName`
 * key, so the list reads in the order it sorts). */
export function shownName(c: Named): string {
  return wordsFor(c) ?? handle(c);
}

/** `handle` under the name; `null` when it is the name. */
export function subtitle(c: Named): string | null {
  return wordsFor(c) === null ? null : handle(c);
}

/** The name and its `subtitle` as one line of text, each in its own direction. */
export function fullName(c: Named): string {
  const [name, sub] = [shownName(c), subtitle(c)];
  if (sub === null) return name;
  return hasRtl(name) ? `\u2068${name}\u2069 (\u2066${sub}\u2069)` : `${name} (${sub})`;
}

/** The identity's usernames besides the one the contact shows by (`username`), as Platform spells
 * them, in the engine's order. */
export function otherUsernames(usernames: readonly string[] | undefined, username: string | null): string[] {
  return (usernames ?? []).filter((n) => n !== username);
}

/** An identity id cut to its ends, for a row with no name yet. */
export function shortId(id: string): string {
  return id.length > 12 ? `${id.slice(0, 6)}…${id.slice(-4)}` : id;
}

/** The avatar's letters (D10): the initials of the name shown, `?` for a row known only by its id. */
export function avatarLetters(c: Pick<ContactSummaryInfo, "alias" | "displayName" | "username">): string {
  return initials(wordsFor(c) ?? c.username ?? "");
}

/** Every avatar's letters, from the name shown: up to two letters; `?` when it has none. */
export function initials(name: string): string {
  // The first letter of each word (a letter, not half of a surrogate pair), first and last word.
  const firsts = (name.match(/\p{L}[\p{L}\p{M}'’-]*/gu) ?? []).map((w) => String.fromCodePoint(w.codePointAt(0)!).toUpperCase());
  const out = firsts.length > 1 ? firsts[0] + firsts[firsts.length - 1] : (firsts[0] ?? "");
  return out || "?";
}

export interface RowChip {
  id: "unavailable";
  text: string;
  tone: Tone;
  /** What the chip means, for its tooltip. */
  detail: string;
}

/** A row's chips (D7): a payment channel that is broken. One still setting up draws none: a payment
 * finishes its setup, so there is nothing to act on. */
export function rowChips(c: Pick<ContactSummaryInfo, "relation" | "channel">): RowChip[] {
  const chips: RowChip[] = [];
  if (c.relation === "contact" && c.channel === "broken")
    chips.push({ id: "unavailable", text: t("contacts.chips.unavailable"), tone: "danger", detail: t("contacts.chips.unavailableDetail") });
  return chips;
}

const RELATIONS: Readonly<Record<UserRelation, string>> = messageTable("contacts.relation", ["contact", "pendingOutgoing", "pendingIncoming", "ignored", "stranger", "isSelf"]);

/** A row's trailing note (D7): which way a request goes, or an ignored sender. */
export function rowNote(c: Pick<ContactSummaryInfo, "relation">): string | null {
  return c.relation === "pendingIncoming" || c.relation === "pendingOutgoing" || c.relation === "ignored" ? RELATIONS[c.relation] : null;
}

/** One group of the list, as the screen draws it. */
export interface Group {
  section: ContactSectionName;
  title: string;
  contacts: ContactSummaryInfo[];
  /** Only Hidden collapses (D5), and not while a search shows it. */
  collapsible: boolean;
  open: boolean;
}

const TITLES: Record<ContactSectionName, (n: number) => string> = {
  requests: (count) => t("contacts.groups.requests", { count }),
  contacts: () => t("contacts.groups.contacts"),
  pending: () => t("contacts.groups.pending"),
  hidden: (count) => t("contacts.groups.hidden", { count }),
};

/** The engine's sections as groups, in its order, empty ones dropped (D1). Hidden is open when
 * the user opened it; a search shows its matches, open and not collapsible (D5). */
export function groups(list: ContactList | undefined, opts: { hiddenOpen: boolean; searching: boolean }): Group[] {
  return (list?.sections ?? [])
    .filter((s) => s.contacts.length > 0)
    .map((s) => {
      const collapsible = s.section === "hidden" && !opts.searching;
      return {
        section: s.section,
        title: TITLES[s.section](s.contacts.length),
        contacts: s.contacts,
        collapsible,
        open: !collapsible || opts.hiddenOpen,
      };
    });
}

/** The row of contact `id` in any group; `null` when the list does not hold it. */
export function findContact(list: ContactList | undefined, id: string | null): ContactSummaryInfo | null {
  if (id === null) return null;
  return list?.sections.flatMap((s) => s.contacts).find((c) => c.contact === id) ?? null;
}

/** Local search debounce (Activity's), network search debounce and limit (iOS), and how many
 * network rows show before "Show more results". */
export const SEARCH_DEBOUNCE_MS = 250;
export const NETWORK_DEBOUNCE_MS = 350;
export const NETWORK_LIMIT = 12;
/** The most a "Show more" asks for: Platform answers at most 100 names a query. */
export const NETWORK_LIMIT_MAX = 96;
export const NETWORK_SHOWN = 3;
const NETWORK_MIN_CHARS = 2;

/** The prefix the network search asks for (D6), without the `@` a username is written with; `null`
 * below two characters. */
export function networkPrefix(text: string): string | null {
  const t = text.trim().replace(/^@/, "");
  return [...t].length >= NETWORK_MIN_CHARS ? t : null;
}

/** The network rows under the local groups: strangers only (the identity itself and everyone it
 * relates to are in the groups already, whatever the local filter matched), at most three; `more`
 * when others remain (iOS `networkResultsSection`). `listed` is everyone the current contact list
 * holds: a cached hit read before its request or contact arrived still says `stranger` (D21). */
/** `anyRelation` keeps every hit `listed` does not hold, whatever its relation: for a surface whose
 * list holds only some sections (Pay's contacts and requests), the rest are found here. */
export function networkHits(hits: UserHit[] | undefined, listed: ContactList | undefined, anyRelation = false, shownLimit = NETWORK_SHOWN): { shown: UserHit[]; more: boolean; count: number } {
  const known = new Set(listed?.sections.flatMap((s) => s.contacts.map((c) => c.contact)));
  const fresh = (hits ?? []).filter((h) => (anyRelation || h.relation === "stranger") && !known.has(h.identity));
  return { shown: fresh.slice(0, shownLimit), more: fresh.length > shownLimit, count: fresh.length };
}

/** What the network search has to show for the prefix typed: `off` below two characters, `loading`
 * until the answer for that very prefix is in (the debounce counts, and so does Try again), then
 * `error` or `done`. A prefix that extends one the network answered with no one (`noneFor`) is
 * `done` at once, with no one: a longer prefix cannot find more. */
export type NetworkSearchState = "off" | "loading" | "error" | "done";

export function networkSearchState(input: {
  typed: string | null;
  /** The debounced prefix the search was last asked for. */
  asked: string | null;
  pending: boolean;
  failed: boolean;
  fetching: boolean;
  noneFor: string | null;
}): NetworkSearchState {
  if (input.typed === null) return "off";
  if (input.asked === input.typed) {
    if (input.failed) return input.fetching ? "loading" : "error";
    if (!input.pending) return "done";
  }
  return input.noneFor !== null && input.typed.toLowerCase().startsWith(input.noneFor.toLowerCase()) ? "done" : "loading";
}

/** A relation as the detail slot names it. */
export function relationTitle(r: UserRelation): string {
  return RELATIONS[r];
}

const CHANNELS: Readonly<Record<ChannelStateName, string>> = messageTable("contacts.channel", ["notEstablished", "setupPending", "ready", "broken"]);

/** The DIP-15 payment channel as the detail slot names it. */
export function channelTitle(c: ChannelStateName): string {
  return CHANNELS[c];
}

/** The pending-setup hint (D8): only while the setup waits for a full unlock. A setup that finishes on its
 * own says nothing. */
export interface SetupHint {
  kind: "unlock";
  text: string;
}

export function setupHint(count: number | undefined, lock: LockStateName | undefined): SetupHint | null {
  if (!count || count <= 0 || lock === undefined) return null;
  if (lock === "unlockedMixingOnly") return { kind: "unlock", text: t("contacts.hint.unlock", { count }) };
  return null;
}

/** Where a key moves the focus among `ids` (the rows in screen order), from `current`; `null`
 * when the key does not move it (D13). */
export function moveFocus(ids: string[], current: string | null, key: string): string | null {
  if (ids.length === 0) return null;
  const i = current === null ? -1 : ids.indexOf(current);
  switch (key) {
    case "ArrowDown":
      return ids[Math.min(i + 1, ids.length - 1)];
    case "ArrowUp":
      return ids[i <= 0 ? 0 : i - 1];
    case "Home":
      return ids[0];
    case "End":
      return ids[ids.length - 1];
    default:
      return null;
  }
}
