// The bell (DASHPAY §4 `NotificationsViewModel`, DP2-09 D11–D13): its popover from the toolbar and
// the Notifications page. Both list the contact requests waiting, with Accept and Ignore, then the
// identity's events: New (unread when the view opened) and, on the page, Earlier.

import { useEffect, useId, useRef, type RefObject } from "react";
import type { ContactSummaryInfo, NetworkInfo, DashPayEventInfo } from "../../api/generated/types";
import { errorMessage } from "../../api/errorText";
import { useBackend } from "../../api/queries";
import { navigate, ui, useUi } from "../../app/ui";
import { DashButton } from "../../components/basics";
import { EmptyArt } from "../../components/emptyArt";
import { EMPTY } from "../../components/emptyStates";
import { usePopoverDismiss } from "../../components/ErrorBoundary";
import { EmptyState, LoadingState } from "../../components/history";
import type { ActionOutcome, ContactActions } from "../../contacts/actions";
import { avatarLetters, shownName, subtitle } from "../../contacts/model";
import { useContactActions, useContactList, useContactsOwner, useHasKeys } from "../../contacts/queries";
import { dayTitle, detailDate, groupByDay, rowWhen } from "../../format/tx";
import { dayKey } from "../../app/localDay";
import { useCompact } from "../../app/layout";
import { device } from "../../app/device";
import { useNotificationPermission } from "../../app/notifyPermission";
import { useKeysFirst } from "../../app/useKeysFirst";
import { useT } from "../../i18n";
import { eventLink, eventText, feedOf, inbox, namesFrom, popoverCut, withoutWaitingRequests, type NameOf } from "../../notifications/model";
import { useEventFeed, useReadOnOpen } from "../../notifications/queries";
import { useReceived } from "../../payments/received";
import { useModel } from "../../onboarding/model";
import { Avatar } from "../contacts/Avatar";
import { staying, useActionToast, useRefocus } from "../contacts/afterAction";
import { Leaving, useLeavingRows, type LeavingProps } from "../../components/leavingRows";
import { RequestButtons, REMOVED_CONTACTS } from "../contacts/RequestButtons";
import { ContactActionTopUp } from "../contacts/RequestButton";
import { Page } from "../Routes";
import { ReceivedSection } from "./Received";
import { GrantSheet } from "../tools/common";

/** What a view of the bell reads: the feed, read on opening, the names its events use, and the
 * actions its request rows run (one model per view, D16). */
function useBell(walletId: string, identity: string) {
  const sort = useUi((s) => s.contactSort);
  const feed = useEventFeed(walletId, identity);
  const unreadAtOpen = useReadOnOpen(walletId, identity, feed);
  const list = useContactList(walletId, identity, sort, "");
  const actions = useContactActions(walletId, identity);
  const hasKeys = useHasKeys(walletId, identity);
  return { feed, shown: feedOf(feed.data?.pages ?? [], unreadAtOpen), nameOf: namesFrom(list.data), actions, hasKeys };
}

/** What a request row's action calls when it ends: the row's contact and place among the rows. */
type RequestDone = (outcome: ActionOutcome | null, contact: string, index: number) => void;

/** A view's request rows after an action (D23, D28): the outcome is said inline while the view
 * is open, else in a toast; a request accepted or ignored leaves, and focus goes to the request
 * now in its place, else to `heading`. */
function useRequestDone(walletId: string, pending: ContactSummaryInfo[], root: RefObject<HTMLElement | null>, heading: () => HTMLElement | null | undefined): RequestDone {
  const toast = useActionToast(walletId);
  const arm = useRefocus(
    (contact) => pending.some((c) => c.contact === contact),
    (i) => staying(root.current?.querySelectorAll<HTMLElement>(".bell-row.has-actions > .bell-row-open") ?? [])[i] ?? heading(),
  );
  return (o, contact, index) => {
    toast(o, false);
    if (o?.ok) arm(contact, index);
  };
}

/** Opens `contact`'s pane in Contacts (D12). */
const openContact = (contact: string) => navigate("contacts", { contact, addContact: null, contactPrefill: null });

/** Opens what an event is about (D12): the contact's pane, or the payment's transaction. */
function openEvent(e: DashPayEventInfo) {
  const link = eventLink(e);
  if (link?.kind === "contact") openContact(link.contact);
  else if (link?.kind === "tx") ui.set({ detail: link.txid });
}

/** The popover under the bell (D11). Escape or a click outside closes it, except while an action
 * or its passphrase prompt is open, and so does focus moving out of it; `close` gives focus back to
 * the bell unless told not to. */
export function NotificationsPopover({
  walletId,
  identity,
  network,
  id,
  close,
}: {
  walletId: string;
  identity: string;
  network: NetworkInfo;
  id: string;
  close: (o?: { refocus?: boolean }) => void;
}) {
  const t = useT();
  const { feed, shown, nameOf, actions, hasKeys } = useBell(walletId, identity);
  useModel(actions);
  const root = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const busy = actions.busy;
  const toppingUp = actions.shortfall !== null;
  const cut = popoverCut(shown);
  const onDone = useRequestDone(walletId, cut.pending, root, () => heading.current);
  useEffect(() => {
    if (!toppingUp) heading.current?.focus();
  }, [toppingUp]);
  usePopoverDismiss(root, busy, close);
  const go = (then: () => void) => {
    close();
    then();
  };
  const payments = useReceived(walletId);
  const empty = feed.isSuccess && cut.pending.length === 0 && cut.fresh.length === 0 && payments.length === 0;
  if (toppingUp) return <ContactActionTopUp actions={actions} network={network} />;
  return (
    <div className="bell-popover card-l1" id={id} role="dialog" aria-labelledby={`${id}-title`} ref={root} data-testid="bell-popover">
      <h2 className="bell-title" id={`${id}-title`} tabIndex={-1} ref={heading}>
        {t("notifications.title")}
      </h2>
      <div className="bell-content">
        {feed.isPending && <p className="placeholder-note">{t("notifications.loading")}</p>}
        {feed.isError && (
          <p className="form-problem" role="alert">
            {t("notifications.readErrorDetail", { error: errorMessage(feed.error) })}
          </p>
        )}
        {empty && (
          <div className="bell-empty" data-testid="bell-empty">
            <EmptyArt id={EMPTY.notifications.art} size={40} />
            <p>{t("notifications.emptyPopover")}</p>
          </div>
        )}
        <ReceivedSection walletId={walletId} network={network} limit={5} onOpen={(txid) => go(() => ui.set({ detail: txid }))} />
        <LeavingRequests emptyAfter={!!empty} contacts={cut.pending} more={cut.morePending} actions={actions} hasKeys={hasKeys} onOpen={(c) => go(() => openContact(c))} onDone={onDone} testId="bell-requests" />
        {cut.fresh.length > 0 && <Events title={t("notifications.section.new")} events={cut.fresh} fresh more={cut.moreFresh} nameOf={nameOf} onOpen={(e) => go(() => openEvent(e))} testId="bell-new" />}
      </div>
      <DashButton variant="tintedBlue" size="small" className="bell-all" data-testid="bell-see-all" onClick={() => go(() => navigate("notifications"))}>
        {t("notifications.seeAll")}
      </DashButton>
      <GrantSheet grants={actions.grants} />
    </div>
  );
}

/** The Notifications page (D12): every request waiting and every event, a page at a time. */
export function NotificationsPage({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const t = useT();
  const { owner } = useContactsOwner(walletId);
  const received = useReceived(walletId);
  let body;
  // Another main identity starts the view over: its own feed, read and marked afresh.
  if (owner.kind === "identity") body = <NotificationsView key={owner.identity} walletId={walletId} identity={owner.identity} network={network} />;
  else if (owner.kind === "starting") body = <LoadingState testId="notifications-starting" text={t("notifications.startingDashPay")} />;
  else if (received.length === 0)
    body = (
      <EmptyState
        testId="notifications-no-identity"
        art={EMPTY.notificationsNoIdentity.art}
        title={EMPTY.notificationsNoIdentity.title}
        action={
          owner.kind === "join" && owner.reason === null && (
            <DashButton variant="filledBlue" data-testid={EMPTY.notificationsNoIdentity.action.testId} onClick={() => navigate("joinDashPay")}>
              {EMPTY.notificationsNoIdentity.action.label}
            </DashButton>
          )
        }
      />
    );
  else body = null;
  return (
    <Page route="notifications">
      <NotificationsOff />
      <div className="notifications" data-testid="notifications-payments">
        <ReceivedSection walletId={walletId} network={network} onOpen={(txid) => ui.set({ detail: txid })} />
      </div>
      {body}
    </Page>
  );
}

/** The OS refused notifications: the page says so, with the way to turn them on where the shell can open its settings. */
function NotificationsOff() {
  const t = useT();
  if (useNotificationPermission() !== "denied") return null;
  return (
    <div className="notifications-off" role="status" data-testid="notifications-off">
      <span>{t("notifications.off")}</span>
      {device.info.capabilities.appSettings && (
        <DashButton variant="tintedBlue" size="small" data-testid="notifications-open-settings" onClick={() => void device.openAppSettings()}>
          {t("notifications.openSettings")}
        </DashButton>
      )}
    </div>
  );
}

function NotificationsView({ walletId, identity, network }: { walletId: string; identity: string; network: NetworkInfo }) {
  const t = useT();
  const { feed, shown: all, nameOf, actions, hasKeys } = useBell(walletId, identity);
  useModel(actions);
  const root = useRef<HTMLDivElement>(null);
  const compact = useCompact();
  // A phone names a waiting request once: in Contact requests, not again under New or a day.
  const shown = compact ? withoutWaitingRequests(all) : all;
  const onDone = useRequestDone(walletId, shown.pending, root, () => root.current?.closest("main")?.querySelector("h1"));
  const hasPayments = useReceived(walletId).length > 0;
  const { requests, fresh, earlier } = inbox(shown);
  if (feed.isPending) return <LoadingState testId="notifications-loading" text={t("notifications.loadingPage")} />;
  if (feed.isError && !feed.data)
    return (
      <EmptyState
        testId="notifications-error"
        title={t("notifications.readError")}
        message={errorMessage(feed.error)}
        action={
          <DashButton variant="tintedBlue" onClick={() => void feed.refetch()}>
            {t("notifications.tryAgain")}
          </DashButton>
        }
      />
    );
  const empty = !hasPayments && shown.pending.length === 0 && shown.fresh.length === 0 && shown.earlier.length === 0 && EMPTY.notifications.action;
  return (
    <div className="notifications" data-testid="notifications" ref={root}>
      {empty && (
        <EmptyState
          testId="notifications-empty"
          art={EMPTY.notifications.art}
          title={EMPTY.notifications.title}
          action={
            <DashButton
              variant="filledBlue"
              data-testid={EMPTY.notifications.action.testId}
              onClick={() => navigate("contacts", { addContact: { walletId, query: "", hit: null }, contact: null, contactPrefill: null })}
            >
              {EMPTY.notifications.action.label}
            </DashButton>
          }
        />
      )}
      <LeavingRequests emptyAfter={!!empty} contacts={shown.pending} requests={compact ? undefined : requests} more={0} actions={actions} hasKeys={hasKeys} onOpen={openContact} onDone={onDone} testId="notifications-requests" />
      {compact ? (
        // A phone lists each waiting request once, under Contact requests, and what was seen by day, as Activity does.
        <>
          {shown.fresh.length > 0 && <Events title={t("notifications.section.new")} events={shown.fresh} fresh more={0} nameOf={nameOf} onOpen={openEvent} timeOnly testId="notifications-new" />}
          {shown.earlier.length > 0 && <EarlierByDay events={shown.earlier} nameOf={nameOf} onOpen={openEvent} />}
        </>
      ) : (
        (fresh.length > 0 || earlier.length > 0) && (
          <div className="inbox-history card-l1">
            {fresh.length > 0 && <Events title={t("notifications.section.new")} events={fresh} fresh more={0} nameOf={nameOf} onOpen={openEvent} testId="notifications-new" />}
            {earlier.length > 0 && <Events title={t("notifications.section.earlier")} events={earlier} fresh={false} more={0} nameOf={nameOf} onOpen={openEvent} testId="notifications-earlier" />}
          </div>
        )
      )}
      {feed.hasNextPage && (
        <DashButton variant="tintedBlue" size="small" data-testid="notifications-more" disabled={feed.isFetchingNextPage} onClick={() => void feed.fetchNextPage()}>
          {feed.isFetchingNextPage ? t("notifications.loading") : t("notifications.showMore")}
        </DashButton>
      )}
      <GrantSheet grants={actions.grants} />
      <ContactActionTopUp actions={actions} network={network} />
    </div>
  );
}

type RequestsProps = {
  contacts: ContactSummaryInfo[];
  requests?: ReturnType<typeof inbox>["requests"];
  more: number;
  actions: ContactActions;
  hasKeys: boolean | undefined;
  onOpen: (contact: string) => void;
  onDone: RequestDone;
  testId: string;
};

/** "Contact requests" while it has any, and while the last one the user removed from it collapses: the section
 * then collapses with it, its title too (components/leavingRows.tsx); unless the view's empty state takes its
 * place (`emptyAfter`), which it then does at once, as before: nothing moves. */
function LeavingRequests({ emptyAfter, ...props }: RequestsProps & { emptyAfter: boolean }) {
  const section = useLeavingRows("request-sections", props.contacts.length > 0 ? [props.contacts] : [], () => "requests", {
    marks: (rows) => rows.map((c) => [REMOVED_CONTACTS, c.contact] as const),
    when: () => !emptyAfter,
  });
  return section.shown.map(({ row, key, leaving }) => (
    <Leaving key={key} leaving={leaving} onGone={() => section.done(key)}>
      {(leave) => <Requests {...props} contacts={row} leave={leave} />}
    </Leaving>
  ));
}

/** "Contact requests": each with Accept and Ignore beside the row that opens its pane (D15). */
function Requests({
  contacts,
  requests,
  more,
  actions,
  hasKeys,
  onOpen,
  onDone,
  testId,
  leave,
}: RequestsProps & { leave: LeavingProps }) {
  const t = useT();
  const titleId = useId();
  const { locale } = useBackend();
  const rows = useLeavingRows(REMOVED_CONTACTS, contacts, (c) => c.contact);
  const keysFirst = useKeysFirst(actions.walletId);
  const keysNoteId = useId();
  return (
    <section className={requests ? "bell-section card-l1 ph-section" : "bell-section ph-section"} aria-labelledby={titleId} data-testid={testId} {...leave}>
      <h3 className="bell-section-title ph-group-title" id={titleId}>
        {t("notifications.section.requests")}
        {requests && <span className="inbox-count">{contacts.length.toLocaleString(locale)}</span>}
      </h3>
      <ul className="bell-rows ph-group">
        {rows.shown.map(({ row: c, key, leaving }) => {
          const sub = subtitle(c);
          const request = requests?.get(c.contact);
          // Its place among the requests still there: focus goes to the one that takes it.
          const i = rows.shown.filter((s) => !s.leaving).findIndex((s) => s.row === c);
          return (
            <Leaving key={key} leaving={leaving} onGone={() => rows.done(key)}>
              {(leave) => (
                <li className="bell-row has-actions" data-testid="bell-request" data-contact={c.contact} {...leave}>
                  <button type="button" className="bell-row-open" onClick={() => onOpen(c.contact)}>
                    {request?.fresh && <span className="bell-dot" aria-label={t("notifications.section.new")} role="img" />}
                    <Avatar letters={avatarLetters(c)} identity={c.contact} />
                    <span className="bell-row-text">
                      <span className="bell-row-title">
                        <bdi>{shownName(c)}</bdi>
                      </span>
                      {sub && (
                        <span className="bell-row-sub">
                          <bdi>{sub}</bdi>
                        </span>
                      )}
                    </span>
                    {request && <span className="bell-row-sub">{detailDate(new Date(request.event.at * 1000), locale)}</span>}
                  </button>
                  <RequestButtons contact={c} actions={actions} hasKeys={hasKeys} keysNoteId={keysNoteId} testPrefix="bell" onDone={(o) => onDone(o, c.contact, i)} />
                </li>
              )}
            </Leaving>
          );
        })}
      </ul>
      {more > 0 && <p className="bell-more">{t("notifications.moreRequests", { count: more })}</p>}
      {(keysFirst || hasKeys === false) && (
        <p className="bell-more" id={keysNoteId} data-testid={`${testId}-enable-first`}>
          {keysFirst ?? t("notifications.enableFirst")}
        </p>
      )}
    </section>
  );
}

/** Seen events, one list per day ("Today", "Yesterday", "October 4, 2026"), each row with its time. */
function EarlierByDay({ events, nameOf, onOpen }: { events: DashPayEventInfo[]; nameOf: NameOf; onOpen: (e: DashPayEventInfo) => void }) {
  const backend = useBackend();
  const now = backend.now();
  return (
    <div className="bell-days" data-testid="notifications-earlier">
      {groupByDay(events, (e) => new Date(e.at * 1000)).map((d) => {
        const day = d.day ? dayKey(d.day) : "undated";
        return (
          <Events
            key={day}
            title={d.day ? dayTitle(d.day, now, backend.locale) : ""}
            events={d.items}
            fresh={false}
            more={0}
            nameOf={nameOf}
            onOpen={onOpen}
            timeOnly
            testId={`notifications-day-${day}`}
          />
        );
      })}
    </div>
  );
}

/** A list of events (D13); a row with somewhere to go is a button (D12). `timeOnly`: the list is
 * one day's, so a row says only its time. */
function Events({
  title,
  events,
  fresh,
  more,
  nameOf,
  onOpen,
  timeOnly = false,
  testId,
}: {
  title: string;
  events: DashPayEventInfo[];
  fresh: boolean;
  more: number;
  nameOf: NameOf;
  onOpen: (e: DashPayEventInfo) => void;
  timeOnly?: boolean;
  testId: string;
}) {
  const t = useT();
  const titleId = useId();
  const backend = useBackend();
  const { locale } = backend;
  const now = backend.now();
  return (
    <section className="bell-section ph-section" aria-labelledby={titleId} data-testid={testId}>
      <h3 className="bell-section-title ph-group-title" id={titleId}>
        {title}
      </h3>
      <ul className="bell-rows ph-group">
        {events.map((e) => {
          const person = e.contact ? nameOf(e.contact) : null;
          const body = (
            <>
              {fresh && <span className="bell-dot" aria-hidden="true" />}
              {person && <Avatar letters={person.letters} identity={e.contact} />}
              <span className="bell-row-text">
                <span className="bell-row-title">{eventText(e, nameOf)}</span>
                <span className="bell-row-sub" title={detailDate(new Date(e.at * 1000), locale)}>
                  {person?.sub && (
                    <>
                      <bdi data-testid="bell-event-who">{person.sub}</bdi>
                      {" · "}
                    </>
                  )}
                  {rowWhen(new Date(e.at * 1000), now, locale, timeOnly)}
                </span>
              </span>
            </>
          );
          return (
            <li key={e.id} className={fresh ? "bell-row is-new" : "bell-row"} data-testid="bell-event" data-kind={e.kind}>
              {eventLink(e) ? (
                <button type="button" className="bell-row-open" onClick={() => onOpen(e)}>
                  {body}
                </button>
              ) : (
                <span className="bell-row-open">{body}</span>
              )}
            </li>
          );
        })}
      </ul>
      {more > 0 && <p className="bell-more">{t("notifications.moreEvents", { count: more })}</p>}
    </section>
  );
}
