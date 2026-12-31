// The Contacts list (DP2-07): the engine's sections as groups (D1, D5), one button per row (D7,
// D13), and the network search under them (D6), or in their place when no contact matches.

import { useId, useRef, type ButtonHTMLAttributes, type KeyboardEvent, type ReactNode } from "react";
import type { ContactSummaryInfo, UserHit } from "../../api/generated/types";
import { Chip, DashButton } from "../../components/basics";
import { avatarLetters, moveFocus, NETWORK_SHOWN, publicly, relationTitle, rowChips, rowNote, shownName, subtitle, type Group, type RowChip } from "../../contacts/model";
import { useT } from "../../i18n";
import { Leaving, useLeavingRows, type LeavingProps } from "../../components/leavingRows";
import { Avatar } from "./Avatar";
import { staying } from "./afterAction";
import { isArriving, REMOVED_CONTACTS, useWithPinned } from "./RequestButtons";

/** A row's chips, each with what it means as its tooltip. */
export function RowChips({ chips, testIds = false }: { chips: RowChip[]; testIds?: boolean }) {
  return chips.map((chip) => (
    <span key={chip.id} title={chip.detail} data-chip={chip.id} data-testid={testIds ? `contact-chip-${chip.id}` : undefined}>
      <Chip tone={chip.tone}>{chip.text}</Chip>
    </span>
  ));
}

/** What a row offers beside its button: a request's Accept and Ignore (DP2-09 D15). */
type RowActions = (c: ContactSummaryInfo) => ReactNode;

/** One row: avatar, name, `@username` under it, and what trails it; `after` sits beside the
 * row's button, as buttons do not nest (DP2-09 D15). */
export function Row({
  letters,
  identity,
  name,
  sub,
  trailing,
  after,
  item,
  ...button
}: { letters: string; identity: string; name: string; sub: string | null; trailing: ReactNode; after?: ReactNode; item?: LeavingProps } & ButtonHTMLAttributes<HTMLButtonElement> &
  Record<`data-${string}`, string | undefined>) {
  return (
    <li className={after ? "contact-row-item has-actions" : undefined} {...item}>
      <button type="button" className="contact-row tx-row ph-row" {...button}>
        <Avatar letters={letters} identity={identity} />
        <span className="contact-row-body ph-stack">
          <span className="contact-row-text tx-row-text">
            <span className="contact-row-name tx-row-title">
              <bdi>{name}</bdi>
            </span>
            {sub && (
              <span className="contact-row-username">
                <bdi>{sub}</bdi>
              </span>
            )}
          </span>
          <span className="contact-row-trailing">{trailing}</span>
        </span>
      </button>
      {after}
    </li>
  );
}

export function ContactGroups({
  groups: listed,
  selected,
  onSelect,
  onToggleHidden,
  rowActions,
  requestsNote,
}: {
  groups: Group[];
  selected: string | null;
  onSelect: (id: string) => void;
  onToggleHidden: () => void;
  rowActions?: RowActions;
  /** Said once under the requests. */
  requestsNote?: ReactNode;
}) {
  const list = useRef<HTMLDivElement>(null);
  const groups = useWithPinned(listed);
  // A group whose every row the user removed collapses as one, its title with it.
  const leaving = useLeavingRows("contact-groups", groups, (g) => g.section, { marks: (g) => g.contacts.map((c) => [REMOVED_CONTACTS, c.contact] as const) });
  // Arrows, Home and End move between the rows of the open groups, across groups (D13).
  const onKeyDown = (e: KeyboardEvent) => {
    const row = (e.target as HTMLElement).closest<HTMLElement>("[data-contact]");
    if (!row) return;
    const ids = groups.filter((g) => g.open).flatMap((g) => g.contacts.map((c) => c.contact));
    const next = moveFocus(ids, row.dataset.contact ?? null, e.key);
    if (next === null) return;
    e.preventDefault();
    staying(list.current?.querySelectorAll<HTMLElement>(`[data-contact="${CSS.escape(next)}"]`) ?? [])[0]?.focus();
  };
  return (
    <div className="tx-groups" ref={list} onKeyDown={onKeyDown} data-testid="contacts-groups">
      {leaving.shown.map(({ row: g, key, leaving: going }) => (
        <Leaving key={key} leaving={going} onGone={() => leaving.done(key)}>
          {(leave) => <ContactGroup group={g} selected={selected} onSelect={onSelect} onToggle={onToggleHidden} rowActions={rowActions} note={g.section === "requests" && requestsNote} leave={leave} />}
        </Leaving>
      ))}
    </div>
  );
}

function ContactGroup({
  group,
  selected,
  onSelect,
  onToggle,
  rowActions,
  note: groupNote,
  leave,
}: {
  leave: LeavingProps;
  group: Group;
  selected: string | null;
  onSelect: (id: string) => void;
  onToggle: () => void;
  rowActions?: RowActions;
  note?: ReactNode;
}) {
  const titleId = useId();
  const rowsId = useId();
  const rows = useLeavingRows(REMOVED_CONTACTS, group.contacts, (c) => c.contact);
  return (
    <section className={`tx-group card-l1 ph-section contacts-group-${group.section}`} aria-labelledby={titleId} data-testid={`contacts-group-${group.section}`} {...leave}>
      <h2 className="contacts-group-title ph-group-title" id={titleId}>
        {group.collapsible ? (
          <button type="button" className="contacts-disclosure" aria-expanded={group.open} aria-controls={rowsId} onClick={onToggle}>
            {group.title}
          </button>
        ) : (
          group.title
        )}
      </h2>
      {group.open && (
        <ul className="tx-group-rows ph-group" id={rowsId}>
          {rows.shown.map(({ row: c, key, leaving }) => {
            const note = rowNote(c);
            return (
              <Leaving key={key} leaving={leaving} onGone={() => rows.done(key)}>
                {(leave) => (
              <Row
                item={leave}
                letters={avatarLetters(c)}
                identity={c.contact}
                name={shownName(c)}
                sub={subtitle(c)}
                trailing={
                  <>
                    <RowChips chips={rowChips(c)} testIds />
                    {note && <span className="contact-row-note">{note}</span>}
                  </>
                }
                data-testid="contact-row"
                data-contact={c.contact}
                data-arriving={(group.section === "contacts" && isArriving(c.contact)) || undefined}
                aria-current={selected === c.contact ? "true" : undefined}
                onClick={() => onSelect(c.contact)}
                after={rowActions?.(c)}
              />
                )}
              </Leaving>
            );
          })}
        </ul>
      )}
      {groupNote}
    </section>
  );
}

/** "Others on DashPay": the users the network search found who are not in the lists above (D6).
 * A row opens that user's card, and "Add contact" beside it says so. While the search runs, its
 * placeholder rows hold the room the answer's rows take (a row's own box, its button's room
 * included), so nothing moves when it arrives. */
export function NetworkResults({
  state,
  waits,
  slow,
  shown,
  more,
  onRetry,
  onPick,
  onMore,
}: {
  state: "loading" | "error" | "done";
  /** It searches once the app is ready to: no rows are on their way yet. */
  waits: boolean;
  /** The error is the engine's deadline (`platform.timeout`). */
  slow: boolean;
  shown: UserHit[];
  more: boolean;
  onRetry: () => void;
  onPick: (hit: UserHit) => void;
  onMore: () => void;
}) {
  const t = useT();
  const titleId = useId();
  const rows = useRef<HTMLUListElement>(null);
  // Arrows, Home and End move between the result rows, as between the contacts above (D13).
  const onKeyDown = (e: KeyboardEvent) => {
    const row = (e.target as HTMLElement).closest<HTMLElement>("[data-identity]");
    if (!row) return;
    const next = moveFocus(shown.map((h) => h.identity), row.dataset.identity ?? null, e.key);
    if (next === null) return;
    e.preventDefault();
    rows.current?.querySelector<HTMLElement>(`[data-identity="${CSS.escape(next)}"]`)?.focus();
  };
  return (
    <section className="tx-group card-l1 contacts-network" aria-labelledby={titleId} aria-busy={state === "loading"} data-testid="contacts-network">
      <h2 className="contacts-group-title" id={titleId}>
        {t("contacts.network.title")}
      </h2>
      {state === "loading" && (
        <>
          <p className={waits ? "contacts-network-note" : "sr-only"} role="status">
            {t(waits ? "dashpay.wait.network" : "contacts.searching")}
          </p>
          {!waits && <ul className="tx-group-rows" aria-hidden="true" data-testid="contacts-network-loading">
            {Array.from({ length: NETWORK_SHOWN }, (_, i) => (
              <li key={i} className="contact-row-item has-actions contact-row-skeleton">
                <span className="contact-row tx-row">
                  <span className="contact-avatar contact-avatar-row" />
                  <span className="contact-row-text tx-row-text">
                    <span className="contact-skeleton-line" />
                    <span className="contact-skeleton-line is-short" />
                  </span>
                </span>
                <span className="contact-row-actions">
                  <span className="dash-button dash-button-tintedBlue dash-button-small">{t("contacts.add")}</span>
                </span>
              </li>
            ))}
          </ul>}
        </>
      )}
      {state === "error" && (
        <p className="contacts-network-note" role="alert" data-testid="contacts-network-error">
          {t(slow ? "common.tookTooLong" : "contacts.searchFailed")}{" "}
          <DashButton variant="tintedBlue" size="small" onClick={onRetry}>
            {t("contacts.tryAgain")}
          </DashButton>
        </p>
      )}
      {state === "done" && shown.length > 0 && (
        <ul className="tx-group-rows" ref={rows} onKeyDown={onKeyDown}>
          {shown.map((h) => {
            const user = publicly(h);
            const name = shownName(user);
            return (
              <Row
                key={h.identity}
                letters={avatarLetters(user)}
                identity={h.identity}
                name={name}
                sub={subtitle(user)}
                trailing={
                  <>
                    {h.relation !== "stranger" && <span className="contact-row-note">{relationTitle(h.relation)}</span>}
                  </>
                }
                data-testid="network-row"
                data-identity={h.identity}
                onClick={() => onPick(h)}
                after={
                  <span className="contact-row-actions">
                    <DashButton variant="tintedBlue" size="small" data-testid="network-row-add" aria-label={t("contacts.network.addName", { name })} onClick={() => onPick(h)}>
                      {t("contacts.add")}
                    </DashButton>
                  </span>
                }
              />
            );
          })}
        </ul>
      )}
      {state === "done" && more && (
        <DashButton variant="tintedBlue" size="small" className="contacts-more" data-testid="contacts-network-more" onClick={onMore}>
          {t("contacts.network.more")}
        </DashButton>
      )}
    </section>
  );
}
