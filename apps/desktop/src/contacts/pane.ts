// The contact pane's view model (DASHPAY §4 `ContactDetailViewModel`, DP2-09): which actions a
// contact's relation offers and why one is held back, the Enable DashPay banner, the payment
// activity's rows and what the detail slot announces. Plain TypeScript over the generated types;
// the actions run in actions.ts, the screen is screens/contacts/ContactPane.tsx.

import type { ActivityFilterName, ContactActivityItem, ContactSummaryInfo, CostTable, PrivateContactDetails } from "../api/generated/types";
import { t } from "../i18n";
import { fullName, relationTitle, shownName } from "./model";

/** What the pane offers (D2): a request to answer, one sent, a contact, or an ignored sender. */
export type PaneActions =
  | { kind: "request"; acceptBlocked: string | null }
  | { kind: "sent" }
  /** `payNote`: why a payment may not go through yet, Pay still offered (DP3-06 D15). */
  | { kind: "contact"; payBlocked: string | null; payNote: string | null }
  | { kind: "ignored" }
  | { kind: "none" };

/** The actions of `c`'s relation; `hasKeys` is whether the main identity has its DashPay keys
 * (`undefined` while unknown: Accept stays offered and the engine refuses if need be), `keysFirst` why
 * the wallet can sign nothing. */
export function paneActions(c: Pick<ContactSummaryInfo, "relation" | "channel" | "displayName" | "username" | "alias" | "contact">, hasKeys: boolean | undefined, keysFirst: string | null = null): PaneActions {
  switch (c.relation) {
    case "pendingIncoming":
      return { kind: "request", acceptBlocked: keysFirst ?? (hasKeys === false ? t("contacts.pane.enableFirst") : null) };
    case "pendingOutgoing":
      return { kind: "sent" };
    case "contact":
      return { kind: "contact", payBlocked: c.channel === "broken" ? t("contacts.pane.cantPay", { name: payeeName(c) }) : null, payNote: payNote(c.channel) };
    case "ignored":
      return { kind: "ignored" };
    default:
      return { kind: "none" };
  }
}

/** Who a held-back Pay names: the display name, else the `@username`. */
function payeeName(c: Pick<ContactSummaryInfo, "displayName" | "username" | "alias" | "contact">): string {
  return shownName({ ...c, alias: null });
}

/** D9, by the DIP-15 channel: only a broken one holds Pay back (DP3-01 D19: a payment finishes a
 * channel's setup, so one still being set up says nothing); one not set up says a payment may not go
 * through yet. */
export function payNote(channel: ContactSummaryInfo["channel"]): string | null {
  return channel === "notEstablished" ? t("contacts.pane.notEstablished") : null;
}

/** The private details' form (D7), from what the engine holds. */
export interface DetailsForm {
  alias: string;
  note: string;
  hidden: boolean;
}

export function detailsForm(d: PrivateContactDetails | undefined): DetailsForm {
  return { alias: d?.alias ?? "", note: d?.note ?? "", hidden: d?.hidden ?? false };
}

/** The details a form saves: trimmed, blank is none (the engine trims too). */
export function detailsOf(f: DetailsForm): PrivateContactDetails {
  const clean = (v: string) => v.trim() || null;
  return { alias: clean(f.alias), note: clean(f.note), hidden: f.hidden };
}

/** Whether the form differs from what was saved. */
export function detailsChanged(f: DetailsForm, saved: PrivateContactDetails | undefined): boolean {
  const a = detailsOf(f);
  const b = detailsOf(detailsForm(saved));
  return a.alias !== b.alias || a.note !== b.note || a.hidden !== b.hidden;
}

/** The Enable DashPay banner (D10): the main identity, when it lacks its DashPay keys (not while
 * that is unknown); `fee` the upgrade's cost in duffs, `null` while unknown. */
export interface EnableBanner {
  identity: string;
  fee: number | null;
}

export function enableBanner(identity: string, hasKeys: boolean | undefined, costs: CostTable | undefined): EnableBanner | null {
  if (hasKeys !== false) return null;
  return { identity, fee: costs ? creditsToDuffs(costs.enableDashpayKeys, costs.creditsPerDuff) : null };
}

/** Credits as duffs, rounded up (a fee is never shown smaller than it is). */
export function creditsToDuffs(credits: string, perDuff: number): number {
  const c = BigInt(credits);
  const p = BigInt(Math.max(1, perDuff));
  return Number((c + p - 1n) / p);
}

/** Android's activity filter (AND-093). */
export const ACTIVITY_FILTERS: { id: ActivityFilterName; readonly title: string }[] = (["all", "sent", "received"] as const).map((id) => ({
  id,
  get title() {
    return t(`contacts.activity.${id}`);
  },
}));

/** An activity row's title and signed amount. */
export function activityRow(item: ContactActivityItem): { title: string; signed: number; pending: boolean } {
  const sent = item.direction === "sent";
  return { title: sent ? t("contacts.activity.sent") : t("contacts.activity.received"), signed: sent ? -item.amount : item.amount, pending: item.height === null };
}

/** D14: what the detail slot announces when the selection changes. */
export function selectionAnnouncement(c: Pick<ContactSummaryInfo, "alias" | "displayName" | "username" | "contact" | "relation"> | null): string {
  return c ? t("contacts.pane.announce", { name: fullName(c), relation: relationTitle(c.relation) }) : "";
}
