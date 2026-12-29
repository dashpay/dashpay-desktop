// The Contacts view model (DP2-07), by parity ID: IOS-072 (the Contacts tab: groups, search,
// hidden, the network search), AND-090 (sort orders, requests section, no-match).

import { describe, expect, it } from "vitest";
import type { ContactList, ContactSummaryInfo, UserHit } from "../api/generated/types";
import {
  avatarLetters,
  channelTitle,
  contactsOwner,
  findContact,
  fullName,
  groups,
  initials,
  moveFocus,
  networkHits,
  networkPrefix,
  networkSearchState,
  relationTitle,
  rowChips,
  rowNote,
  setupHint,
  shortId,
  shownName,
  SORTS,
  subtitle,
} from "./model";

const ID = (n: number) => `${n}`.padStart(2, "0").repeat(22);

const summary = (n: number, s: Partial<ContactSummaryInfo> = {}): ContactSummaryInfo => ({
  contact: ID(n),
  username: null,
  displayName: null,
  alias: null,
  relation: "contact",
  hidden: false,
  channel: "ready",
  since: null,
  lastActivityAt: null,
  unverified: false,
  ...s,
});

const list = (sections: Partial<Record<"requests" | "contacts" | "pending" | "hidden", ContactSummaryInfo[]>>, updating = false): ContactList => ({
  sections: (["requests", "contacts", "pending", "hidden"] as const).map((section) => ({ section, contacts: sections[section] ?? [] })),
  updating,
});

const hit = (n: number, relation: UserHit["relation"] = "stranger"): UserHit => ({
  identity: ID(n),
  username: `user${n}`,
  displayName: null,
  avatarUrl: null,
  relation,
  unverified: false,
});

describe("Contacts view model", () => {
  it("IOS-072 shows the main identity's contacts, a contested identity's, and the Join prompt without one", () => {
    expect(contactsOwner({ kind: "ready", main: "M" })).toEqual({ kind: "identity", identity: "M" });
    expect(contactsOwner({ kind: "contestPending", identity: "C", label: "al", endsAt: null, votePollMs: null, others: [] })).toEqual({ kind: "identity", identity: "C" });
    expect(contactsOwner({ kind: "noIdentity", reason: "watchOnly" })).toEqual({ kind: "join", reason: "watchOnly" });
    expect(contactsOwner({ kind: "registering", draft: "1" })).toEqual({ kind: "registering" });
    expect(contactsOwner(undefined)).toEqual({ kind: "starting" });
    // (A status that cannot be read is the hook's `error`.) The engine says `startupIncomplete`
    // only while no identity is on file (BL-153 D2).
    expect(contactsOwner({ kind: "startupIncomplete", startup: "partialAccountsPending" })).toEqual({ kind: "starting" });
  });

  it("IOS-072 groups requests, contacts, pending and hidden in that order, with iOS's titles, empty ones dropped", () => {
    const l = list({ requests: [summary(1), summary(2)], contacts: [summary(3)], hidden: [summary(4)] });
    const g = groups(l, { hiddenOpen: false, searching: false });
    expect(g.map((x) => x.title)).toEqual(["Contact requests (2)", "My contacts", "Hidden (1)"]);
    expect(g.map((x) => x.open)).toEqual([true, true, false]);
    expect(g.map((x) => x.collapsible)).toEqual([false, false, true]);
    expect(groups(l, { hiddenOpen: true, searching: false }).at(-1)!.open).toBe(true);
    // A search that matches hidden contacts shows them, and Hidden does not collapse meanwhile.
    expect(groups(l, { hiddenOpen: false, searching: true }).at(-1)).toMatchObject({ open: true, collapsible: false });
    expect(groups(undefined, { hiddenOpen: false, searching: false })).toEqual([]);
  });

  it("IOS-072 names a row by alias, display name, username, else the short id, with @username under it", () => {
    expect(shownName(summary(1, { alias: " Judy (work) ", displayName: "Judy", username: "judy" }))).toBe("Judy (work)");
    expect(shownName(summary(1, { alias: " ", displayName: "Bob Builder", username: "bob" }))).toBe("Bob Builder");
    expect(shownName(summary(1, { username: "dave" }))).toBe("@dave");
    expect(shownName(summary(7))).toBe(shortId(ID(7)));
    expect(shortId("4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF")).toBe("4EfA9J…iSeF");
    expect(subtitle(summary(1, { displayName: "Bob Builder", username: "bob" }))).toBe("@bob");
    expect(subtitle(summary(1, { username: "dave" }))).toBeNull();
    expect(subtitle(summary(7))).toBeNull();
  });

  it("tells a display name from the username it copies, and says who is behind it", () => {
    const named = { displayName: "dave", username: null };
    expect([shownName(summary(7, named)), subtitle(summary(7, named))]).toEqual(["dave", shortId(ID(7))]);
    // The username itself is written with its @, which no display name starts with.
    expect([shownName(summary(1, { username: "dave" })), subtitle(summary(1, { username: "dave" }))]).toEqual(["@dave", null]);
    expect(subtitle(summary(1, { displayName: "dave", username: "dave" }))).toBe("@dave");
    // The user's own alias is first, and the person is still beside it.
    expect([shownName(summary(7, { alias: "Mum" })), subtitle(summary(7, { alias: "Mum" }))]).toEqual(["Mum", shortId(ID(7))]);
  });

  it("puts the name and who it is in one line, each in its own direction", () => {
    expect(fullName(summary(1, { displayName: "Bob Builder", username: "bob" }))).toBe("Bob Builder (@bob)");
    expect(fullName(summary(7, { displayName: "bob" }))).toBe(`bob (${shortId(ID(7))})`);
    expect(fullName(summary(1, { username: "bob" }))).toBe("@bob");
    expect(fullName(summary(7))).toBe(shortId(ID(7)));
    expect(fullName(summary(1, { displayName: "דנה", username: "dana" }))).toBe("\u2068דנה\u2069 (\u2066@dana\u2069)");
  });

  it("IOS-072 avatar initials: first and last word, letters only, ? without any", () => {
    expect(initials("Bob Builder")).toBe("BB");
    expect(initials("carol")).toBe("C");
    expect(initials("Grace Brewster Hopper")).toBe("GH");
    expect(initials("élodie d’arc")).toBe("ÉD");
    expect(avatarLetters(summary(1, { displayName: "Bob Builder", username: "bob" }))).toBe("BB");
    expect(avatarLetters(summary(1, { alias: "Judy (work)", displayName: "Judy" }))).toBe("JW");
    expect(avatarLetters(summary(1))).toBe("?");
    expect(initials("12 34")).toBe("?");
    expect(initials("𝒜lice")).toBe("𝒜");
  });

  it("the network search is loading until the typed prefix's own answer is in, and never says no one matched before it knows", () => {
    const idle = { pending: false, failed: false, fetching: false, noneFor: null };
    expect(networkSearchState({ ...idle, typed: null, asked: null })).toBe("off");
    // Clearing the field hides the search at once, whatever was asked last.
    expect(networkSearchState({ ...idle, typed: null, asked: "ma" })).toBe("off");
    // The debounce has not asked for the typed prefix yet: an earlier prefix's answer is not its answer.
    expect(networkSearchState({ ...idle, typed: "ma", asked: null })).toBe("loading");
    expect(networkSearchState({ ...idle, typed: "mar", asked: "ma" })).toBe("loading");
    expect(networkSearchState({ ...idle, typed: "ma", asked: "ma", pending: true, fetching: true })).toBe("loading");
    expect(networkSearchState({ ...idle, typed: "ma", asked: "ma" })).toBe("done");
    expect(networkSearchState({ ...idle, typed: "ma", asked: "ma", failed: true })).toBe("error");
    // Try again shows the search running, not the old error.
    expect(networkSearchState({ ...idle, typed: "ma", asked: "ma", failed: true, fetching: true })).toBe("loading");
    // A prefix that found no one: a longer one is answered already, in any letter case, and a
    // different one is not.
    expect(networkSearchState({ ...idle, typed: "ZQx", asked: "zq", noneFor: "zq" })).toBe("done");
    expect(networkSearchState({ ...idle, typed: "zqx", asked: "zqx", pending: true, fetching: true, noneFor: "zq" })).toBe("done");
    expect(networkSearchState({ ...idle, typed: "za", asked: "zq", noneFor: "zq" })).toBe("loading");
    expect(networkSearchState({ ...idle, typed: "zqx", asked: "zqx", failed: true, noneFor: "zq" })).toBe("error");
  });

  it("IOS-072 marks the channel on rows, never the data's trust; requests and pending say which way they go", () => {
    expect(rowChips(summary(1, { channel: "setupPending" }))).toEqual([]);
    expect(rowChips(summary(1, { channel: "broken", unverified: true })).map((c) => c.text)).toEqual(["Payments unavailable"]);
    expect(rowChips(summary(1, { unverified: true }))).toEqual([]);
    // A request has no channel yet.
    expect(rowChips(summary(1, { relation: "pendingIncoming", channel: "notEstablished" }))).toEqual([]);
    expect(rowNote({ relation: "pendingIncoming" })).toBe("Request received");
    expect(rowNote({ relation: "pendingOutgoing" })).toBe("Request sent");
    expect(rowNote({ relation: "ignored" })).toBe("Ignored");
    expect(rowNote({ relation: "contact" })).toBeNull();
  });

  it("AND-090 offers Android's four orders, by name first", () => {
    expect(SORTS.map((s) => s.id)).toEqual(["displayName", "username", "dateAdded", "lastActivity"]);
    expect(SORTS.map((s) => s.title)).toEqual(["Name", "Username", "Date added", "Last activity"]);
  });

  it("IOS-072 searches the network from two characters, latest prefix trimmed", () => {
    expect(networkPrefix("")).toBeNull();
    expect(networkPrefix(" a ")).toBeNull();
    expect(networkPrefix(" al ")).toBe("al");
    expect(networkPrefix("@al")).toBe("al");
    expect(networkPrefix("@a")).toBeNull();
    // Two characters, not two UTF-16 units.
    expect(networkPrefix("𝒜")).toBeNull();
  });

  it("IOS-072 shows at most three network hits, strangers only: the identity and its relations are listed above", () => {
    const hits = [hit(0, "isSelf"), hit(1, "contact"), hit(2, "ignored"), hit(3), hit(4), hit(5), hit(6, "pendingIncoming"), hit(7)];
    expect(networkHits(hits, undefined)).toEqual({ shown: [hit(3), hit(4), hit(5)], more: true, count: 4 });
    expect(networkHits(hits.slice(0, 5), undefined)).toEqual({ shown: [hit(3), hit(4)], more: false, count: 2 });
    expect(networkHits([], undefined)).toEqual({ shown: [], more: false, count: 0 });
    expect(networkHits(undefined, undefined)).toEqual({ shown: [], more: false, count: 0 });
  });

  it("keeps every relation the list does not hold when asked (Pay lists contacts and requests only)", () => {
    const hits = [hit(0, "isSelf"), hit(1, "contact"), hit(2, "ignored"), hit(3, "pendingOutgoing")];
    const listed = list({ contacts: [summary(1)] });
    expect(networkHits(hits, listed, true)).toEqual({ shown: [hit(0, "isSelf"), hit(2, "ignored"), hit(3, "pendingOutgoing")], more: false, count: 3 });
  });

  it("IOS-072 drops a cached stranger hit the contact list now holds (D21)", () => {
    // Hit 3 was read as a stranger; since then its request arrived and the list holds it.
    const hits = [hit(3), hit(4), hit(5), hit(7)];
    const listed = list({ requests: [summary(3, { relation: "pendingIncoming" })] });
    expect(networkHits(hits, listed)).toEqual({ shown: [hit(4), hit(5), hit(7)], more: false, count: 3 });
  });

  it("IOS-072 names the relation and the payment channel in the detail slot", () => {
    expect(relationTitle("pendingOutgoing")).toBe("Request sent");
    expect(relationTitle("stranger")).toBe("Not a contact");
    expect(channelTitle("setupPending")).toBe("Setting up");
    expect(channelTitle("broken")).toBe("Unavailable");
  });

  it("finds the selected contact in any group, and nothing for an id the list does not hold", () => {
    const l = list({ requests: [summary(1)], hidden: [summary(2)] });
    expect(findContact(l, ID(2))).toEqual(summary(2));
    expect(findContact(l, ID(3))).toBeNull();
    expect(findContact(l, null)).toBeNull();
    expect(findContact(undefined, ID(1))).toBeNull();
  });

  it("IOS-072 says why contacts still set up: unlock when unlocked for mixing only, finishing when unlocked", () => {
    expect(setupHint(1, "unlockedMixingOnly")).toEqual({ kind: "unlock", text: "Unlock to finish setting up 1 contact" });
    expect(setupHint(3, "unlocked")).toBeNull();
    expect(setupHint(2, "unencrypted")).toBeNull();
    expect(setupHint(0, "unlockedMixingOnly")).toBeNull();
    expect(setupHint(undefined, "unlocked")).toBeNull();
    expect(setupHint(2, undefined)).toBeNull();
    // The lock screen covers Contacts then.
    expect(setupHint(2, "locked")).toBeNull();
  });

  it("moves the keyboard focus down, up, to the ends, and stays in bounds", () => {
    const ids = ["a", "b", "c"];
    expect(moveFocus(ids, null, "ArrowDown")).toBe("a");
    expect(moveFocus(ids, "a", "ArrowDown")).toBe("b");
    expect(moveFocus(ids, "c", "ArrowDown")).toBe("c");
    expect(moveFocus(ids, "b", "ArrowUp")).toBe("a");
    expect(moveFocus(ids, "a", "ArrowUp")).toBe("a");
    expect(moveFocus(ids, "b", "End")).toBe("c");
    expect(moveFocus(ids, "c", "Home")).toBe("a");
    expect(moveFocus(ids, "a", "Enter")).toBeNull();
    expect(moveFocus([], null, "ArrowDown")).toBeNull();
  });
});
