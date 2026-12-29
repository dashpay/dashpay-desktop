// A contact request's Accept and Ignore beside its row (DP2-09 D15), in the Contacts list and in
// the bell; `testPrefix` names them (`<prefix>-accept`, `<prefix>-ignore`). Accepting plays in place:
// the Accept control turns into a ring while the network answers, the ring closes into a check, the
// row leaves, and the new contact arrives in My Contacts.

import { useRef, useSyncExternalStore } from "react";
import type { ContactSummaryInfo } from "../../api/generated/types";
import { device } from "../../app/device";
import { useKeysFirst } from "../../app/useKeysFirst";
import { DashButton } from "../../components/basics";
import { markRemoved, unmarkRemoved } from "../../components/leavingRows";
import { SETTLE_HOLD_MS, type ActionOutcome, type ContactActions } from "../../contacts/actions";
import { shownName } from "../../contacts/model";
import { t, useT } from "../../i18n";
import type { Group } from "../../contacts/model";
import { useModel } from "../../onboarding/model";

/** How long the check draws before the row leaves, and how long it takes to leave (ms). */
const CHECK_MS = 360;
const LEAVE_MS = 220;

const reducedMotion = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** Requests being accepted here, with their row and place: the list keeps each in Contact Requests
 * until its moment has played, whatever a re-read in between says (`withPinned`). */
const pinned = new Map<string, { row: ContactSummaryInfo; index: number }>();
const pinListeners = new Set<() => void>();
let pinVersion = 0;
const pinChanged = () => {
  pinVersion++;
  for (const l of pinListeners) l();
};
const subscribePins = (l: () => void) => {
  pinListeners.add(l);
  return () => void pinListeners.delete(l);
};

/** `groups` with every pinned request back in Contact Requests at its place, and out of the others. */
export function useWithPinned(groups: Group[]): Group[] {
  useSyncExternalStore(subscribePins, () => pinVersion);
  if (pinned.size === 0) return groups;
  // A group the pinned row alone filled (a first contact's My Contacts) waits for it too.
  const others = groups
    .map((g) => (g.section === "requests" ? g : { ...g, contacts: g.contacts.filter((c) => !pinned.has(c.contact)) }))
    .filter((g, i) => g.section === "requests" || g.contacts.length > 0 || groups[i].contacts.length === 0);
  const requests = others.find((g) => g.section === "requests") ?? { section: "requests" as const, title: "", contacts: [], collapsible: false, open: true };
  const contacts = [...requests.contacts];
  for (const [id, p] of pinned) if (!contacts.some((c) => c.contact === id)) contacts.splice(Math.min(p.index, contacts.length), 0, p.row);
  const merged = { ...requests, title: t("contacts.groups.requests", { count: contacts.length }), contacts };
  return others.some((g) => g.section === "requests") ? others.map((g) => (g.section === "requests" ? merged : g)) : [merged, ...others];
}

/** Contacts just accepted here: their row in My Contacts arrives with a short fade (`isArriving`). */
const arrivals = new Set<string>();

/** Whether `contact` was accepted here a moment ago: its new row fades in as it mounts. */
export function isArriving(contact: string): boolean {
  return arrivals.has(contact);
}

/** The ring that turns into a check, drawn inside the Accept control in place of its label. */
export function AcceptMark() {
  return (
    <svg className="accept-mark" viewBox="0 0 24 24" aria-hidden="true">
      <circle className="accept-mark-ring" cx="12" cy="12" r="9" />
      <path className="accept-mark-check" d="M7.5 12.5 10.5 15.5 16.5 9" />
    </svg>
  );
}

/** The moment once the network said yes (the check shows while `ContactActions.isSettling`): a
 * success haptic, then (`row`) the row collapses out of its list. Resolves when it is done; the
 * lists re-read after it. */
export async function acceptMoment(row: HTMLElement | null, contact: string): Promise<void> {
  const reduced = reducedMotion();
  device.haptic("success");
  await wait(reduced ? 120 : CHECK_MS);
  arrivals.add(contact);
  setTimeout(() => arrivals.delete(contact), 1500);
  if (!row || typeof row.animate !== "function") return;
  row.dataset.leaving = "";
  // The last request takes its section (title and card) with it, gap and all, so nothing below jumps.
  const section = row.closest<HTMLElement>(REQUEST_SECTIONS);
  const others = [...(row.parentElement?.children ?? [])].filter((el) => el !== row && !(el as HTMLElement).dataset.leaving && !el.hasAttribute("data-collapsing"));
  const leave = section && others.length === 0 ? section : row;
  const height = leave.getBoundingClientRect().height;
  const gap = leave === section ? parseFloat(getComputedStyle(section.parentElement ?? section).rowGap) || 0 : 0;
  const frames: Keyframe[] = reduced
    ? [{ opacity: 1 }, { opacity: 0 }]
    : [
        { height: `${height}px`, opacity: 1, marginBlockEnd: "0px" },
        { height: "0px", opacity: 0, marginBlockEnd: `${-gap}px` },
      ];
  leave.style.overflow = "hidden";
  const animation = leave.animate(frames, { duration: LEAVE_MS, easing: "cubic-bezier(0.2, 0, 0, 1)", fill: "forwards" });
  await animation.finished.catch(() => undefined);
  // Should the re-read keep the row (another surface acted), it comes back with the Accept.
  setTimeout(() => {
    animation.cancel();
    leave.style.overflow = "";
    delete row.dataset.leaving;
  }, SETTLE_HOLD_MS);
}

/** The list an ignored request is marked removed in, for its row to collapse (components/leavingRows.tsx). */
export const REMOVED_CONTACTS = "contacts";

/** The lists whose last request leaves with its section: Contact Requests and the bell's. */
const REQUEST_SECTIONS = '[data-testid="contacts-group-requests"], [data-testid="notifications-requests"]';

export function RequestButtons({
  contact: c,
  actions,
  hasKeys,
  keysNoteId,
  testPrefix,
  onDone,
}: {
  contact: ContactSummaryInfo;
  actions: ContactActions;
  hasKeys: boolean | undefined;
  /** The list's line that says a wallet without its keys can't accept. */
  keysNoteId: string;
  testPrefix: string;
  /** Gets the outcome (`null`: cancelled, or another action ran). */
  onDone?: (outcome: ActionOutcome | null) => void;
}) {
  useModel(actions);
  const t = useT();
  const keysFirst = useKeysFirst(actions.walletId);
  const root = useRef<HTMLSpanElement>(null);
  const name = shownName(c);
  const done = actions.isSettling(c.contact);
  const accepting = actions.isRunning("accept", c.contact);
  const ignoring = actions.isRunning("ignore", c.contact);
  const phase = done ? "done" : accepting ? "accepting" : "idle";
  return (
    <span className="contact-row-actions" ref={root}>
      <DashButton
        variant="filledBlue"
        size="small"
        className="accept-button"
        data-testid={`${testPrefix}-accept`}
        data-phase={phase}
        aria-label={phase !== "idle" ? t("contacts.request.acceptingName", { name }) : t("contacts.request.acceptName", { name })}
        title={hasKeys === false ? t("contacts.pane.enableFirst") : undefined}
        disabled={actions.busy || hasKeys === false || keysFirst !== null || done}
        why={keysFirst}
        whyId={keysNoteId}
        onClick={() => {
          const li = root.current?.closest("li");
          if (li?.closest('[data-testid="contacts-group-requests"]')) {
            pinned.set(c.contact, { row: c, index: [...(li.parentElement?.children ?? [])].indexOf(li) });
            pinChanged();
          }
          void actions
            .accept(c.contact, name, () => acceptMoment(root.current?.closest<HTMLElement>(".contact-row-item, .bell-row") ?? null, c.contact))
            .then((o) => {
              if (pinned.delete(c.contact)) pinChanged();
              onDone?.(o);
            });
        }}
      >
        <span className="accept-label">{t("contacts.request.accept")}</span>
        <AcceptMark />
      </DashButton>
      <DashButton
        variant="tintedGray"
        size="small"
        data-testid={`${testPrefix}-ignore`}
        aria-label={ignoring ? t("contacts.request.ignoringName", { name }) : t("contacts.request.ignoreName", { name })}
        disabled={actions.busy || done}
        onClick={() => {
          markRemoved(REMOVED_CONTACTS, c.contact);
          void actions.ignore(c.contact).then((o) => {
            if (!o?.ok) unmarkRemoved(REMOVED_CONTACTS, c.contact);
            onDone?.(o);
          });
        }}
      >
        {ignoring ? t("contacts.request.ignoring") : t("contacts.request.ignore")}
      </DashButton>
    </span>
  );
}
