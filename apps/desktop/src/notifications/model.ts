// The bell's view model (DASHPAY §4 `NotificationsViewModel`, DP2-09 D11–D13): an event's line,
// where a click on it leads, the popover's cut of the feed, and what the opening marks read.
// Plain TypeScript over the generated types; the queries are in queries.ts, the screens in
// screens/notifications.

import type { ContactList, ContactSummaryInfo, DashPayEventInfo, DashPayEventPage } from "../api/generated/types";
import { avatarLetters, publicly, shownName, subtitle } from "../contacts/model";
import { t } from "../i18n";

/** A contact id as the identity's contact list names it, else its shortened id (D13): `sub` is what
 * a row shows under the name. */
export type NameOf = (contact: string) => { name: string; sub: string | null; letters: string };

export function namesFrom(list: ContactList | undefined): NameOf {
  const byId = new Map<string, ContactSummaryInfo>();
  for (const s of list?.sections ?? []) for (const c of s.contacts) byId.set(c.contact, c);
  return (id) => {
    const c = byId.get(id) ?? publicly({ identity: id, displayName: null, username: null });
    return { name: shownName(c), sub: subtitle(c), letters: avatarLetters(c) };
  };
}

/** D13: an event's line. */
export function eventText(e: Pick<DashPayEventInfo, "kind" | "contact" | "reference">, nameOf: NameOf): string {
  const who = e.contact ? nameOf(e.contact).name : t("notifications.event.someone");
  const username = `@${e.reference ?? ""}`;
  switch (e.kind) {
    case "requestReceived":
      return t("notifications.event.requestReceived", { who });
    case "requestAccepted":
      return t("notifications.event.requestAccepted", { who });
    case "contactEstablished":
      return t("notifications.event.contactEstablished", { who });
    case "paymentReceived":
      return t("notifications.event.paymentReceived", { who });
    case "usernameRegistered":
      return t("notifications.event.usernameRegistered", { username });
    case "contestWon":
      return t("notifications.event.contestWon", { username });
    case "contestLost":
      return t("notifications.event.contestLost", { username });
    case "contestLocked":
      return t("notifications.event.contestLocked", { username });
  }
}

/** Where a click on an event leads (D12): the contact's pane, the payment's transaction, or
 * nowhere (the name events). */
export type EventLink = { kind: "contact"; contact: string } | { kind: "tx"; txid: string } | null;

export function eventLink(e: Pick<DashPayEventInfo, "kind" | "contact" | "reference">): EventLink {
  if (e.kind === "paymentReceived" && e.reference) return { kind: "tx", txid: e.reference };
  if (e.contact && (e.kind === "requestReceived" || e.kind === "requestAccepted" || e.kind === "contactEstablished"))
    return { kind: "contact", contact: e.contact };
  return null;
}

/** The newest event id of a page, for `mark_read` (D11); `null` when it holds none. */
export function newestId(page: Pick<DashPayEventPage, "new" | "earlier"> | undefined): number | null {
  const ids = [...(page?.new ?? []), ...(page?.earlier ?? [])].map((e) => e.id);
  return ids.length ? Math.max(...ids) : null;
}

/** How many requests and new events the popover lists before "N more" (D11). */
export const POPOVER_ROWS = 5;
/** Events one page of the Notifications page asks for (D12). */
export const EVENTS_PAGE = 50;

/** The feed split for a view: an event unread when the view opened stays under New for that
 * opening (`unreadAtOpen`), so marking it read does not move it under the pointer (D11). */
export interface Feed {
  pending: ContactSummaryInfo[];
  fresh: DashPayEventInfo[];
  earlier: DashPayEventInfo[];
}

export function feedOf(pages: DashPayEventPage[], unreadAtOpen: ReadonlySet<number>): Feed {
  // Newest first by when each happened: a restore journals old events late, in no time order.
  const events = pages.flatMap((p) => [...p.new, ...p.earlier]).sort((a, b) => b.at - a.at || b.id - a.id);
  return {
    pending: pages[0]?.pending ?? [],
    fresh: events.filter((e) => e.readAt === null || unreadAtOpen.has(e.id)),
    earlier: events.filter((e) => e.readAt !== null && !unreadAtOpen.has(e.id)),
  };
}

/** The feed without the "sent you a contact request" events of requests still waiting: a phone
 * lists each such person once, under Contact requests with its Accept and Ignore. */
export function withoutWaitingRequests(feed: Feed): Feed {
  const waiting = new Set(feed.pending.map((c) => c.contact));
  const listed = (e: DashPayEventInfo) => e.kind === "requestReceived" && e.contact !== null && waiting.has(e.contact);
  return { pending: feed.pending, fresh: feed.fresh.filter((e) => !listed(e)), earlier: feed.earlier.filter((e) => !listed(e)) };
}

/** The desktop's inbox: each waiting request paired with its latest inbound event, the rest apart. */
export function inbox(feed: Feed) {
  const pending = new Set(feed.pending.map((contact) => contact.contact));
  const requests = new Map<string, { event: DashPayEventInfo; fresh: boolean }>();
  function collect(events: DashPayEventInfo[], fresh: boolean) {
    for (const event of events) {
      if (event.kind !== "requestReceived" || !event.contact || !pending.has(event.contact)) continue;
      const previous = requests.get(event.contact);
      if (!previous || previous.event.id < event.id) requests.set(event.contact, { event, fresh });
    }
  }
  collect(feed.fresh, true);
  collect(feed.earlier, false);
  const separate = (event: DashPayEventInfo) => !event.contact || requests.get(event.contact)?.event.id !== event.id;
  return { requests, fresh: feed.fresh.filter(separate), earlier: feed.earlier.filter(separate) };
}

/** The popover's cut (D11): at most POPOVER_ROWS requests and new events, and how many more. */
export function popoverCut(feed: Feed): { pending: ContactSummaryInfo[]; morePending: number; fresh: DashPayEventInfo[]; moreFresh: number } {
  return {
    pending: feed.pending.slice(0, POPOVER_ROWS),
    morePending: Math.max(0, feed.pending.length - POPOVER_ROWS),
    fresh: feed.fresh.slice(0, POPOVER_ROWS),
    moreFresh: Math.max(0, feed.fresh.length - POPOVER_ROWS),
  };
}
