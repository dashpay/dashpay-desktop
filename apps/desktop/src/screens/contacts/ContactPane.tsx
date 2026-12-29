// The Contacts detail slot (DP2-07 D11, D12; DP2-09): Add Contact (DP2-08, a search, a scan or a
// `dashpay://user` link), else the selected contact's pane (its actions, payment activity and
// private details), else a prompt to pick one.

import { payByUsername, TipButton } from "../dashpay/TipAddresses";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import type { ActivityFilterName, ContactActivityItem, ContactDetailInfo, ContactSummaryInfo, NetworkInfo } from "../../api/generated/types";
import { errorMessage } from "../../api/errorText";
import { useBackend } from "../../api/queries";
import { AmountText, DashButton, Icon } from "../../components/basics";
import { EmptyArt } from "../../components/emptyArt";
import { CopyValue } from "../../components/detail";
import { EmptyState, useRowContext, type RowContext } from "../../components/history";
import { ChoiceSheet, FoldOnPhone, SwitchInput } from "../../components/adaptive";
import { InsetGroup } from "../../components/InsetGroup";
import { useCompact } from "../../app/layout";
import { useKeysFirst } from "../../app/useKeysFirst";
import { FiatLine } from "../../fiat/rates";
import { openActivity, openPayContact, ui } from "../../app/ui";
import type { ActionOutcome, ContactActions } from "../../contacts/actions";
import { avatarLetters, channelTitle, otherUsernames, relationTitle, rowChips, shownName, subtitle } from "../../contacts/model";
import { ACTIVITY_FILTERS, activityRow, detailsChanged, detailsForm, detailsOf, paneActions, type DetailsForm } from "../../contacts/pane";
import { useContactActivity, useContactDetail } from "../../contacts/queries";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { dayTitle, detailDate, groupByDay, timeOfDay } from "../../format/tx";
import { dayKey } from "../../app/localDay";
import { RowChips } from "./ContactList";
import { AcceptMark, acceptMoment } from "./RequestButtons";
import { focusInView, takeDetailFocus, useActionToast, useRefocus } from "./afterAction";
import { profileAvatarKey } from "../../dashpay/profileQueries";
import { Avatar } from "./Avatar";
import { usePushedPane } from "../../components/PushedPane";
import { TopBarEnd } from "../../components/compactShell";
import { Dropdown } from "../../components/Dropdown";
import { VectorIcon } from "../../components/icons/vector";
import { usePageStack } from "../../app/navigation";

/** What the selected contact's pane acts with (DP2-09 D16): the identity's actions, and whether
 * it has its DashPay keys (`undefined` while unknown). */
export interface PaneContext {
  walletId: string;
  identity: string;
  network: NetworkInfo;
  actions: ContactActions;
  hasKeys: boolean | undefined;
}

export function ContactPane({ adding, selected, pane }: { adding: ReactNode; selected: ContactSummaryInfo | null; pane: PaneContext | null }) {
  const t = useT();
  const compact = useCompact();
  let slot;
  if (adding) slot = adding;
  else if (selected && pane) slot = <Selected key={selected.contact} contact={selected} pane={pane} />;
  else
    slot = <EmptyState testId="contact-pane-empty" art="contacts" title={t("contacts.pane.empty")} message={t("contacts.pane.emptyMessage")} />;
  // On a phone the pane is a page of its own, over the list; back closes it. A contact's page names
  // the person large in its header; once that has scrolled under the top bar, the bar names them.
  const [nameGone, setNameGone] = useState(false);
  const title = adding ? t("contacts.addContact.title") : selected && nameGone ? shownName(selected) : "";
  const open = !!adding || (selected !== null && pane !== null);
  const pushed = usePushedPane<HTMLElement>(open, title, closePane);
  useEffect(() => {
    setNameGone(false);
    const heading = pushed.ref.current?.querySelector("#contact-detail-name");
    const bar = document.querySelector('[data-testid="compact-topbar"]');
    if (!heading || !bar || adding) return;
    const under = Math.round(bar.getBoundingClientRect().bottom);
    const watch = new IntersectionObserver(([e]) => setNameGone(!e.isIntersecting && e.boundingClientRect.top < under), { rootMargin: `-${under}px 0px 0px 0px` });
    watch.observe(heading);
    return () => watch.disconnect();
  }, [selected?.contact, adding, pushed.className]);
  // Closing, the pane keeps what it showed while open as it slides out.
  const shownSlot = useRef(slot);
  if (open) shownSlot.current = slot;
  if (!pushed.shown) return null;
  return (
    <aside ref={pushed.ref} className={`contacts-pane${pushed.className}`} aria-label={t("contacts.pane.label")} data-testid="contacts-pane" {...pushed.props}>
      {pushed.closing ? shownSlot.current : slot}
      {compact && !adding && selected && pane && selected.relation === "contact" && !pushed.closing && (
        <ContactMore key={`${pane.walletId}:${pane.identity}:${selected.contact}`} identity={selected.contact} username={selected.username} />
      )}
    </aside>
  );
}

const closePane = () => ui.set({ contact: null, addContact: null, contactPrefill: null });

/** A phone's ⋯ in a contact's top bar: what the page does besides Pay (Send tip), in the shared menu. */
function ContactMore({ identity, username }: { identity: string; username: string | null }) {
  const t = useT();
  const top = usePageStack().at(-1);
  const [open, setOpen] = useState(false);
  // Send opens once the pick has closed the menu: a page left with its menu open would keep it.
  const [picked, setPicked] = useState(false);
  useEffect(() => {
    if (!picked) return;
    setPicked(false);
    payByUsername(identity, username);
  }, [picked, identity, username]);
  if (top !== "contacts") return null;
  const send = t("dashpay.tips.send");
  return (
      <TopBarEnd>
        <Dropdown<string | null>
          role="menu"
          open={open}
          onOpenChange={setOpen}
          value={null}
          options={[{ value: "tip", text: send, content: send, testId: "contact-more-tip" }]}
          onPick={(v) => v === "tip" && setPicked(true)}
          label={t("contacts.pane.moreActions")}
          trigger={<VectorIcon name="more" size={24} />}
          triggerProps={{ className: "compact-icon-button", "data-testid": "contact-more", "aria-label": t("contacts.pane.moreActions") }}
          align="end"
          className="contact-more"
        />
      </TopBarEnd>
  );
}

/** The selected contact: its row's facts at once, then what its detail adds (DP2-09 D1). */
function Selected({ contact: c, pane }: { contact: ContactSummaryInfo; pane: PaneContext }) {
  const t = useT();
  const { locale } = useBackend();
  const sub = subtitle(c);
  const chips = rowChips(c);
  // Only a contact has private details (DP2-09 D7); every row has its other usernames.
  const detail = useContactDetail(pane.walletId, pane.identity, c.contact);
  const others = otherUsernames(detail.data?.usernames, c.username);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (takeDetailFocus(c.contact)) focusInView(heading.current);
  }, [c.contact]);
  const facts = (
    <dl className="about-list contact-detail-facts">
      <dt>{t("contacts.pane.identity")}</dt>
      <dd data-testid="contact-detail-identity">
        <CopyValue value={c.contact} action={t("contacts.pane.copyIdentity")} mono truncate line />
      </dd>
      {others.length > 0 && (
        <>
          <dt>{t("contacts.pane.otherUsernames")}</dt>
          <dd data-testid="contact-detail-other-usernames">
            {others.map((n, i) => (
              <span key={n}>
                {i > 0 && t("common.listSeparator")}
                <bdi className="verbatim">@{n}</bdi>
              </span>
            ))}
          </dd>
        </>
      )}
      <dt className="contact-fact-relation">{t("contacts.pane.relation")}</dt>
      <dd className="contact-fact-relation" data-testid="contact-detail-relation">
        {relationTitle(c.relation)}
      </dd>
      {c.relation === "contact" && (
        <>
          <dt className="contact-fact-channel">{t("contacts.pane.payments")}</dt>
          <dd className="contact-fact-channel" data-testid="contact-detail-channel">
            {channelTitle(c.channel)}
          </dd>
        </>
      )}
      {c.since !== null && (
        <>
          {/* When the row's time was: a contact's start, else its request's. */}
          <dt>{t(`contacts.pane.since.${c.relation}`)}</dt>
          <dd>{detailDate(new Date(c.since * 1000), locale)}</dd>
        </>
      )}
    </dl>
  );
  return (
    <section className="add-contact contact-detail card-l1" aria-labelledby="contact-detail-name" data-testid="contact-detail">
      <header className="contact-detail-header">
        <Avatar letters={avatarLetters(c)} size="pane" identity={c.contact} avatarKey={profileAvatarKey(detail.data?.profile)} />
        <div className="contact-detail-names">
          <h2 ref={heading} id="contact-detail-name" className="add-contact-title verbatim" tabIndex={-1}>
            <bdi>{shownName(c)}</bdi>
          </h2>
          {sub && (
            <p className="contact-row-username">
              <bdi>{sub}</bdi>
            </p>
          )}
          {chips.length > 0 && (
            <p className="contact-detail-chips">
              <RowChips chips={chips} />
            </p>
          )}
        </div>
      </header>
      {/* A phone keeps the person's page social: the ID and the dates open in a sheet. */}
      <InsetGroup className="contact-detail-more">
        <FoldOnPhone title={t("common.details")} testId="contact-detail-more">
          {facts}
        </FoldOnPhone>
      </InsetGroup>
      <PaneButtons contact={c} pane={pane} locked={!!detail.data?.paymentLock} />
      {c.relation === "contact" && (
        <>
          {detail.data && <PrivateDetails walletId={pane.walletId} contact={c} detail={detail.data} actions={pane.actions} />}
          {detail.isError && (
            <p className="form-problem" role="alert">
              {t("contacts.pane.unreadable", { error: errorMessage(detail.error) })}
            </p>
          )}
          <Activity contact={c.contact} pane={pane} />
        </>
      )}
    </section>
  );
}

/** The relation's actions (D2). Pay and "Accept and
 * pay" open Pay ▸ To a contact on it (DP3-06 D15); `locked`: a payment to it may have been sent. */
function PaneButtons({ contact: c, pane, locked }: { contact: ContactSummaryInfo; pane: PaneContext; locked: boolean }) {
  const t = useT();
  const actions = useModel(pane.actions);
  const offer = paneActions(c, pane.hasKeys, useKeysFirst(pane.walletId));
  const compact = useCompact();
  const busy = actions.busy;
  const toast = useActionToast(pane.walletId);
  const noteId = useId();
  const area = useRef<HTMLDivElement>(null);
  const arm = useRefocus((kind) => kind === offer.kind, () => area.current);
  const done = (o: ActionOutcome | null) => {
    toast(o, false);
    if (o?.ok) arm(offer.kind);
  };
  const accepted = actions.isSettling(c.contact);
  const pay = () => openPayContact({ walletId: pane.walletId, identity: pane.identity, contact: c.contact });
  let buttons;
  let note: string | null = null;
  switch (offer.kind) {
    case "request":
      note = offer.acceptBlocked;
      buttons = (
        <>
          <DashButton
            key="accept"
            variant="filledBlue"
            className="accept-button"
            data-testid="contact-accept"
            data-phase={accepted ? "done" : actions.isRunning("accept", c.contact) ? "accepting" : "idle"}
            aria-label={accepted || actions.isRunning("accept", c.contact) ? t("contacts.request.accepting") : undefined}
            disabled={busy || offer.acceptBlocked !== null || accepted}
            why={offer.acceptBlocked}
            whyId={noteId}
            onClick={() => void actions.accept(c.contact, shownName(c), () => acceptMoment(null, c.contact)).then(done)}
          >
            <span className="accept-label">{t("contacts.request.accept")}</span>
            <AcceptMark />
          </DashButton>
          {/* A phone answers a request with two buttons; once a contact, its page offers Pay. */}
          {!compact && (
            <DashButton key="acceptPay" variant="tintedBlue" data-testid="contact-accept-pay" disabled={busy || offer.acceptBlocked !== null || accepted} why={offer.acceptBlocked} whyId={noteId} onClick={pay}>
              {t("contacts.pane.acceptPay")}
            </DashButton>
          )}
          <DashButton key="ignore" variant="tintedGray" data-testid="contact-ignore" disabled={busy || accepted} onClick={() => void actions.ignore(c.contact).then(done)}>
            {actions.isRunning("ignore", c.contact) ? t("contacts.request.ignoring") : t("contacts.request.ignore")}
          </DashButton>
        </>
      );
      break;
    case "sent":
      note = t("contacts.pane.sentNote");
      break;
    case "contact":
      // A lock resolves on the Pay tab, so Pay leads there even on a broken channel.
      note = locked ? t("contacts.pane.lockedNote") : (offer.payBlocked ?? offer.payNote);
      buttons = (
        <DashButton key="pay" variant="filledBlue" data-testid="contact-pay" disabled={offer.payBlocked !== null && !locked} onClick={pay}>
          {t("contacts.pane.pay")}
        </DashButton>
      );
      break;
    case "ignored":
      note = t("contacts.pane.ignoredNote");
      buttons = (
        <DashButton key="unignore" variant="tintedBlue" data-testid="contact-unignore" disabled={busy} onClick={() => void actions.unignore(c.contact).then(done)}>
          {actions.isRunning("unignore", c.contact) ? t("contacts.pane.unignoring") : t("contacts.pane.unignore")}
        </DashButton>
      );
      break;
  }
  return (
    <div className="contact-pane-actions" data-testid="contact-pane-actions" ref={area}>
      <div className="contact-pane-message">
        {note && (
          <p className="placeholder-note" id={noteId} data-testid="contact-pane-note">
            {note}
          </p>
        )}
      </div>
      <div className="contact-pane-action-slot">
        {buttons}
        {/* A phone keeps Send tip in the top bar's ⋯: Pay is the page's one button. */}
        {c.relation === "contact" && !compact && <TipButton walletId={pane.walletId} identity={c.contact} username={c.username} />}
      </div>
    </div>
  );
}

/** "Only visible to you" (D7): alias, note and Hide, saved and published together. A re-read of
 * the saved details updates the fields the user has not edited; Hide shows what is saved, or the
 * value being saved. */
function PrivateDetails({ walletId, contact: c, detail, actions }: { walletId: string; contact: ContactSummaryInfo; detail: ContactDetailInfo; actions: ContactActions }) {
  useModel(actions);
  const t = useT();
  const id = useId();
  const saved = detailsForm(detail.privateDetails);
  const [base, setBase] = useState(saved);
  const [text, setText] = useState({ alias: saved.alias, note: saved.note });
  if (base.alias !== saved.alias || base.note !== saved.note) {
    setBase(saved);
    setText((t) => ({ alias: t.alias === base.alias ? saved.alias : t.alias, note: t.note === base.note ? saved.note : t.note }));
  }
  const [hiding, setHiding] = useState<boolean | null>(null);
  // Once the re-read holds the value Hide saved, it is the saved one.
  if (hiding !== null && hiding === saved.hidden) setHiding(null);
  const form: DetailsForm = { ...text, hidden: hiding ?? saved.hidden };
  const busy = actions.busy;
  const saving = actions.isRunning("details", c.contact);
  const toast = useActionToast(walletId);
  const save = (f: DetailsForm) =>
    actions.saveDetails(c.contact, detailsOf(f)).then((o) => {
      toast(o, false);
      return o;
    });
  return (
    <section className="contact-pane-section" aria-labelledby={`${id}-title`} data-testid="contact-private">
      <h3 id={`${id}-title`} className="contact-pane-heading">
        {t("contacts.details.title")}
      </h3>
      <form
        className="contact-details-form"
        onSubmit={(e) => {
          e.preventDefault();
          void save(form);
        }}
      >
        <label className="form-field">
          {t("contacts.details.alias")}
          <input data-testid="contact-alias" value={form.alias} disabled={busy} onChange={(e) => setText({ ...text, alias: e.target.value })} />
        </label>
        <label className="form-field">
          {t("contacts.details.note")}
          <textarea className="contact-note" data-testid="contact-note" rows={3} value={form.note} disabled={busy} onChange={(e) => setText({ ...text, note: e.target.value })} />
        </label>
        <label className="check-row contact-hide">
          <SwitchInput
            data-testid="contact-hide"
            checked={form.hidden}
            disabled={busy}
            onChange={(e) => {
              // Hide saves at once, with the alias and note as last saved (D7); a refusal or a
              // cancel shows the saved value again.
              const hidden = e.target.checked;
              setHiding(hidden);
              void save({ ...saved, hidden }).then((o) => {
                if (!o?.ok) setHiding(null);
              });
            }}
          />
          {t("contacts.details.hide")}
        </label>
        <span className="add-contact-actions">
          <DashButton variant="tintedBlue" type="submit" data-testid="contact-details-save" disabled={busy || !detailsChanged(form, detail.privateDetails)}>
            {saving ? t("contacts.details.saving") : t("contacts.details.save")}
          </DashButton>
        </span>
      </form>
    </section>
  );
}

/** The payments with the contact (D8): All / Sent / Received, newest first, a page at a time. */
function Activity({ contact, pane }: { contact: string; pane: PaneContext }) {
  const t = useT();
  const id = useId();
  const [filter, setFilter] = useState<ActivityFilterName>("all");
  const [choosing, setChoosing] = useState(false);
  const chosen = ACTIVITY_FILTERS.find((f) => f.id === filter) ?? ACTIVITY_FILTERS[0];
  const activity = useContactActivity(pane.walletId, pane.identity, contact, filter);
  const ctx = useRowContext(pane.network);
  const items = activity.data?.pages.flatMap((p) => p.items) ?? [];
  const compact = useCompact();
  // A phone shows no payment history that has none: Pay above is the next step without one.
  if (compact && filter === "all" && activity.isSuccess && items.length === 0 && !activity.hasNextPage) return null;
  return (
    <section className="contact-pane-section" aria-labelledby={`${id}-title`} data-testid="contact-activity">
      {compact ? (
        // A phone's filter is an icon by the heading, which names the payments shown while it is on.
        <div className="contact-activity-head">
          <h3 id={`${id}-title`} className="contact-pane-heading">
            {t("contacts.activity.title")}
          </h3>
          {/* One button: the choice it shows and its disc, so what looks tappable is. */}
          <button
            type="button"
            className="contact-activity-filter-open"
            data-testid="contact-activity-filter-open"
            data-active={filter !== "all" || undefined}
            aria-haspopup="dialog"
            aria-label={filter === "all" ? t("contacts.activity.filter") : t("contacts.activity.filterOn", { choice: chosen.title })}
            onClick={() => setChoosing(true)}
          >
            <span className="contact-activity-chosen" data-testid="contact-activity-chosen">
              {filter === "all" ? "" : chosen.title}
            </span>
            <span className="filter-button" data-active={filter !== "all" || undefined}>
              <VectorIcon name="sliders" size={24} />
            </span>
          </button>
        </div>
      ) : (
        <>
          <h3 id={`${id}-title`} className="contact-pane-heading">
            {t("contacts.activity.title")}
          </h3>
          <div className="segmented" role="group" aria-label={t("contacts.activity.filter")} data-testid="contact-activity-filter">
            {ACTIVITY_FILTERS.map((f) => (
              <button key={f.id} type="button" className="segment" aria-pressed={filter === f.id} onClick={() => setFilter(f.id)}>
                {f.title}
              </button>
            ))}
          </div>
        </>
      )}
      {choosing && (
        <ChoiceSheet
          title={t("contacts.activity.filter")}
          choices={ACTIVITY_FILTERS.map((f) => ({ value: f.id, label: f.title, testId: `contact-activity-filter-${f.id}` }))}
          current={filter}
          onPick={setFilter}
          testId="contact-activity-filter-sheet"
          onClose={() => setChoosing(false)}
        />
      )}
      {activity.isPending && <p className="placeholder-note">{t("contacts.activity.loading")}</p>}
      {activity.isError && (
        <p className="form-problem" role="alert">
          {t("contacts.activity.failed", { error: errorMessage(activity.error) })}{" "}
          <DashButton variant="tintedBlue" size="small" onClick={() => void activity.refetch()}>
            {t("contacts.tryAgain")}
          </DashButton>
        </p>
      )}
      {activity.isSuccess && items.length === 0 && (
        <p className="placeholder-note contact-activity-empty" data-testid="contact-activity-empty">
          <EmptyArt id="activity" size={40} />
          <span>{t("contacts.activity.empty")}</span>
        </p>
      )}
      {items.length > 0 &&
        // A phone groups the payments by day, as Activity does, each row with its time and value.
        (compact ? (
          <ActivityByDay items={items} ctx={ctx} />
        ) : (
          <ul className="tx-group-rows contact-activity-rows">
            {items.map((item) => (
              <ActivityRow key={`${item.txid}:${item.direction}`} item={item} ctx={ctx} />
            ))}
          </ul>
        ))}
      {activity.hasNextPage && (
        <DashButton
          variant="tintedBlue"
          size="small"
          data-testid="contact-activity-more"
          disabled={activity.isFetchingNextPage}
          onClick={() => void activity.fetchNextPage()}
        >
          {activity.isFetchingNextPage ? t("contacts.activity.loadingMore") : t("contacts.activity.more")}
        </DashButton>
      )}
    </section>
  );
}

const activityDate = (item: ContactActivityItem) => (item.timestamp === null ? null : new Date(item.timestamp * 1000));

/** A payment with the contact; a tap opens its transaction. `byDay`: the row sits under its day,
 * so it says only its time, and its value under the amount. */
function ActivityRow({ item, ctx, byDay = false }: { item: ContactActivityItem; ctx: RowContext; byDay?: boolean }) {
  const t = useT();
  const row = activityRow(item);
  const at = activityDate(item);
  return (
    <li className="tx-row-item">
      <button type="button" className="tx-row" data-testid="contact-activity-row" data-txid={item.txid} onClick={() => (item.source === "core" ? ui.set({ detail: item.txid }) : item.coreTxid ? ui.set({ detail: item.coreTxid }) : openActivity())}>
        <Icon id={item.direction === "sent" ? "txSent" : "txReceived"} size={30} className="tx-row-icon" />
        <span className="tx-row-text">
          <span className="tx-row-title">{row.title}</span>
          <span className="tx-row-subtitle">
            <span className="tx-row-time">{row.pending ? t("contacts.activity.pending") : at ? (byDay ? timeOfDay(at, ctx.locale) : detailDate(at, ctx.locale)) : ""}</span>
          </span>
        </span>
        <span className="tx-row-trailing">
          <AmountText className="tx-row-amount" text={ctx.discreet ? ctx.display.masked() : ctx.display.brief(row.signed, true)} unitName={ctx.display.name} title={ctx.discreet ? undefined : `${ctx.display.exact(row.signed, true)} ${ctx.display.name}`} />
          {byDay && <FiatLine fiat={ctx.fiat} duffs={row.signed} hidden={ctx.discreet} className="tx-row-fiat" testId="contact-activity-fiat" />}
        </span>
      </button>
    </li>
  );
}

/** The payments by day ("Today", "October 4, 2026"), each row with its time; undated ones last. */
function ActivityByDay({ items, ctx }: { items: ContactActivityItem[]; ctx: RowContext }) {
  const t = useT();
  const id = useId();
  return (
    <div className="contact-activity-days">
      {groupByDay(items, activityDate).map((d) => {
        const key = d.day ? dayKey(d.day) : "undated";
        return (
          <div key={key} className="contact-activity-day" role="group" aria-labelledby={`${id}-${key}`} data-testid={`contact-activity-day-${key}`}>
            <h4 className="contact-activity-day-title" id={`${id}-${key}`}>
              {d.day ? dayTitle(d.day, ctx.now, ctx.locale) : t("components.history.undated")}
            </h4>
            <ul className="tx-group-rows contact-activity-rows">
              {d.items.map((item) => (
                <ActivityRow key={`${item.txid}:${item.direction}`} item={item} ctx={ctx} byDay />
              ))}
            </ul>
          </div>
        );
      })}
    </div>
  );
}
