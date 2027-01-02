// List-mode transaction presentation (UX-SPEC §4.9, §5.4, §5.5, §5.7), ported from
// Sources/WalletFeatures/Common/Presentation.swift so both stacks title, chip and group
// transactions the same way.

import { createElement, type ReactNode } from "react";
import type { TxCategoryName, TxCounterparty, TxPurpose, TxRow, TxStatusInfo, TxTypeName } from "../api/generated/types";
import { avatarLetters, fullName, publicly, shownName, subtitle } from "../contacts/model";
import { t } from "../i18n";

export const TxTitle = {
  get received() {
    return t("activity.tx.received");
  },
  get sent() {
    return t("activity.tx.sent");
  },
  get sentToYourself() {
    return t("activity.tx.sentToYourself");
  },
  /** A CoinJoin round, collateral or denomination: past activity, named so it reads right with mixing off. */
  get mixing() {
    return t("components.history.coinjoin");
  },
  get coinJoinSend() {
    return t("activity.tx.coinJoinSend");
  },
  get masternodeReward() {
    return t("activity.tx.masternodeReward");
  },
  get mined() {
    return t("activity.tx.mined");
  },
  get providerTransaction() {
    return t("activity.tx.providerTransaction");
  },
  /** Dash into Shielded. The three move names are the owner's spelling, not sentence case. */
  get shield() {
    return t("activity.tx.shield");
  },
  /** Shielded out to the wallet's Dash or Platform balance. */
  get unshield() {
    return t("activity.tx.unshield");
  },
  /** Dash into Platform or an identity's balance; also a lock whose purpose the engine has not said. */
  get topUp() {
    return t("activity.tx.topUp");
  },
  /** Platform out to Dash, as the engine's record of the move says. An unlock with no record is "Received":
   * someone else's payment from Platform or Shielded arrives as one too. */
  get withdraw() {
    return t("activity.tx.withdraw");
  },
  get identityRegistration() {
    return t("activity.tx.identityRegistration");
  },
  get invitation() {
    return t("activity.tx.invitation");
  },
  get chipPending() {
    return t("activity.tx.chipPending");
  },
  get chipInstantSend() {
    return t("activity.tx.chipInstantSend");
  },
  get chipConflicted() {
    return t("activity.tx.chipConflicted");
  },
  get chipAbandoned() {
    return t("activity.tx.chipAbandoned");
  },
  get chipNotAccepted() {
    return t("activity.tx.chipNotAccepted");
  },
  get locked() {
    return t("activity.tx.locked");
  },
  get today() {
    return t("activity.tx.today");
  },
  get yesterday() {
    return t("activity.tx.yesterday");
  },
};

export type MixingGroup = { kind: "mixingGroup"; rows: TxRow[] };

const MIXING: TxTypeName[] = [
  "recvWithCoinJoin",
  "coinJoinMixing",
  "coinJoinCollateralPayment",
  "coinJoinMakeCollaterals",
  "coinJoinCreateDenominations",
];

export function typeTitle(type: TxTypeName, category: TxCategoryName | null, amount: number): string {
  if (category === "reward" && type !== "generated") return TxTitle.masternodeReward;
  switch (type) {
    case "recvWithAddress":
    case "recvFromOther":
    case "dustReceive":
      return TxTitle.received;
    case "sendToAddress":
    case "sendToOther":
      return TxTitle.sent;
    case "sendToSelf":
      return TxTitle.sentToYourself;
    case "coinJoinSend":
      return TxTitle.coinJoinSend;
    case "generated":
      return TxTitle.mined;
    case "masternodeRegistration":
    case "masternodeUpdate":
      return TxTitle.providerTransaction;
    case "assetLock":
      return TxTitle.topUp;
    case "platformTransfer":
      return TxTitle.received;
    default:
      return MIXING.includes(type) ? TxTitle.mixing : amount >= 0 ? TxTitle.received : TxTitle.sent;
  }
}

const usernameHandle = (username: string) => `@${username.replace(/^@/, "")}`;

/** What a Platform funding paid for, when the engine's registration or shield records say. */
export function purposeTitle(purpose: TxPurpose | undefined): string | null {
  if (!purpose) return null;
  switch (purpose.kind) {
    case "usernameRegistration":
      return t("activity.tx.usernameRegistration", { username: usernameHandle(purpose.username) });
    case "shield":
      return TxTitle.shield;
    case "shieldPayment":
      return t("pay.route.sentToShielded");
    case "platformTopUp":
    case "identityTopUp":
      return TxTitle.topUp;
    case "identityRegistration":
      return TxTitle.identityRegistration;
    case "invitation":
      return TxTitle.invitation;
    case "fromPlatform":
      return TxTitle.withdraw;
    case "fromShielded":
      return TxTitle.unshield;
    default:
      return null;
  }
}

/** Rich form of `purposeTitle`: keeps a `@username` handle in a bidi-isolated LTR run so RTL
 * layouts never move `@` after the name. */
export function purposeTitleNode(purpose: TxPurpose | undefined): ReactNode | null {
  if (!purpose) return null;
  if (purpose.kind === "usernameRegistration") {
    return t.rich("activity.tx.usernameRegistration", {
      username: createElement("bdi", { dir: "ltr" }, usernameHandle(purpose.username)),
    });
  }
  return purposeTitle(purpose);
}

/** How a DashPay counterparty (DP3-02) is named: its display name (the contact chose it), else
 * `@username`, else the shortened identity id. */
export function contactName(c: TxCounterparty | undefined): string | null {
  return c ? shownName(publicly(c)) : null;
}

/** The counterparty in one line, where nothing stands beside the name (contacts' `fullName`). */
export function contactLine(c: TxCounterparty | undefined): string | null {
  return c ? fullName(publicly(c)) : null;
}

/** Who that counterparty is, beside its display name (contacts' `subtitle`); `null` when it is the name. */
export function contactHandle(c: TxCounterparty | undefined): string | null {
  return c ? subtitle(publicly(c)) : null;
}

/** The initials avatar's letters for a counterparty (DP3-07 D1): those of the name `contactName`
 * shows; `null` while it has none, or a name with no letter, so the row keeps its type icon. */
export function contactLetters(c: TxCounterparty | undefined): string | null {
  const letters = c ? avatarLetters(publicly(c)) : "?";
  return letters === "?" ? null : letters;
}

/** The label the engine itself gives the address an own unshield pays into (dw-engine `shielded_pool.rs`). */
export const UNSHIELD_LABEL = "Unshield";

/** What a row's markup calls it: its txid. What Platform saw at an address has the address in its id
 * (dw-engine `platform_moves.rs`, `seen-<height>-<address>`), and a username paid from Platform its identity
 * (`platform_register.rs`, `register-<draft>-<identity>`): a number stands for each there. */
export const rowMark = (txid: string): string =>
  txid.replace(/((?:seen|register)-\d+-)(.+)$/, (_, head: string, tail: string) => head + [...tail].reduce((n, c) => (Math.imul(n, 31) + c.charCodeAt(0)) >>> 0, 7));

/** `row` without who it is with, any address, and what the user wrote about it: it then reads by what kind of
 * payment it is (Home's History while balances are hidden, DP3-07 D8). */
export function withoutNames<T extends Pick<TxRow, "txType" | "address" | "label" | "counterparty" | "purpose">>(row: T): T {
  return {
    ...row,
    address: null,
    label: isUnshieldLabel(row) ? row.label : null,
    counterparty: undefined,
    purpose: row.purpose?.kind === "usernameRegistration" ? { kind: "identityRegistration" } : row.purpose,
  };
}
/** A row's label, the engine's own one in the app's language: on what comes from Platform, not known to be another
 * move. The same word on any other row is the user's. */
const isUnshieldLabel = (row: Pick<TxRow, "label" | "txType" | "purpose">) =>
  row.label === UNSHIELD_LABEL && row.txType === "platformTransfer" && (row.purpose === undefined || row.purpose === null || row.purpose.kind === "fromShielded");
const labelTitle = (row: Pick<TxRow, "label" | "txType" | "purpose">) => (isUnshieldLabel(row) ? TxTitle.unshield : row.label);

/** Label first, then the DashPay contact's name (DP3-02), then the type title. Never the raw
 * address. A row's title comes only from here (U-03 D14). On a phone the contact comes first and
 * its note goes under it (`txNoteLine`). */
export function txTitle(row: Pick<TxRow, "txType" | "category" | "amount" | "label" | "counterparty" | "purpose">, contactFirst = false): string {
  const contact = contactName(row.counterparty);
  return (contactFirst && contact) || labelTitle(row) || contact || purposeTitle(row.purpose) || typeTitle(row.txType, row.category, row.amount);
}

/** Rich form of `txTitle` for rendered titles, isolating `@username` handles as LTR runs. */
export function txTitleNode(row: Pick<TxRow, "txType" | "category" | "amount" | "label" | "counterparty" | "purpose">, contactFirst = false): ReactNode {
  const contact = contactName(row.counterparty);
  const contactNode = contact && contact.startsWith("@") ? createElement("bdi", { dir: "ltr" }, contact) : contact;
  return (contactFirst && contactNode) || labelTitle(row) || contactNode || purposeTitleNode(row.purpose) || typeTitle(row.txType, row.category, row.amount);
}

export function txNoteLine(row: Pick<TxRow, "label" | "counterparty">): string | null {
  const note = row.label?.trim() || null;
  return note !== null && contactName(row.counterparty) !== null ? note : null;
}

/** Who a payment is with, in the activity row's words: the DashPay contact (`contactName`),
 * else the address label, else a shortened address. */
export function detailWho(row: Pick<TxRow, "label" | "txType" | "purpose" | "address" | "counterparty">): string | null {
  const label = labelTitle(row)?.trim() || null;
  return contactName(row.counterparty) ?? label ?? (row.address ? shortAddress(row.address) : null);
}

/** What happened, in the activity row's words: a username registration's purpose, else the type
 * title (`Sent`, `Received`, `Mixing`, …). */
export function detailWhat(row: Pick<TxRow, "txType" | "category" | "amount" | "purpose">): string {
  return purposeTitle(row.purpose) ?? typeTitle(row.txType, row.category, row.amount);
}

/** Rich form of `detailWhat` for rendered detail headings, isolating `@username` handles as LTR runs. */
export function detailWhatNode(row: Pick<TxRow, "txType" | "category" | "amount" | "purpose">): ReactNode {
  return purposeTitleNode(row.purpose) ?? typeTitle(row.txType, row.category, row.amount);
}

/** What a row says aloud about its contact when the title is something else, a label
 * (DP3-07 D13): the avatar is decoration, so "from Bob Builder" / "to Bob Builder"; `null` when the
 * title already names the contact or the row has no named contact. */
export function contactAside(row: Pick<TxRow, "amount" | "counterparty">, title: string): string | null {
  const name = contactName(row.counterparty);
  if (name === null || title === name) return null;
  return t(row.amount < 0 ? "activity.tx.contactTo" : "activity.tx.contactFrom", { name });
}

/** Rich form of `contactAside`, isolating `@username` handles as LTR runs. */
export function contactAsideNode(row: Pick<TxRow, "amount" | "counterparty">, title: string): ReactNode | null {
  const name = contactName(row.counterparty);
  if (name === null || title === name) return null;
  const key = row.amount < 0 ? "activity.tx.contactTo" : "activity.tx.contactFrom";
  return name.startsWith("@") ? t.rich(key, { name: createElement("bdi", { dir: "ltr" }, name) }) : t(key, { name });
}

/** dash-qt `TransactionTableModel::formatTxType`: the Type column of table mode. */
export function tableTypeTitle(type: TxTypeName): string {
  switch (type) {
    case "recvWithAddress":
      return t("activity.tx.table.recvWithAddress");
    case "recvFromOther":
      return t("activity.tx.table.recvFromOther");
    case "recvWithCoinJoin":
      return t("activity.tx.table.recvWithCoinJoin");
    case "sendToAddress":
    case "sendToOther":
      return t("activity.tx.table.sendToAddress");
    case "sendToSelf":
      return t("activity.tx.table.sendToSelf");
    case "generated":
      return t("activity.tx.table.generated");
    case "coinJoinMixing":
      return t("activity.tx.table.coinJoinMixing");
    case "coinJoinCollateralPayment":
      return t("activity.tx.table.coinJoinCollateralPayment");
    case "coinJoinMakeCollaterals":
      return t("activity.tx.table.coinJoinMakeCollaterals");
    case "coinJoinCreateDenominations":
      return t("activity.tx.table.coinJoinCreateDenominations");
    case "coinJoinSend":
      return t("activity.tx.table.coinJoinSend");
    case "platformTransfer":
      return t("activity.tx.table.platformTransfer");
    case "dustReceive":
      return t("activity.tx.table.dustReceive");
    case "dataTransaction":
      return t("activity.tx.table.dataTransaction");
    case "masternodeRegistration":
      return t("activity.tx.table.masternodeRegistration");
    case "masternodeUpdate":
      return t("activity.tx.table.masternodeUpdate");
    case "assetLock":
      return t("activity.tx.table.assetLock");
    case "other":
      return t("activity.tx.table.otherType");
  }
}

/** Table mode's Address / Label column (dash-qt): the label, else the DashPay contact's name
 * (DP3-02, U-03 D14), else the address, else "(n/a)". */
export function rowParty(row: Pick<TxRow, "address" | "label" | "txType" | "purpose" | "counterparty">): string {
  return labelTitle(row) || contactLine(row.counterparty) || row.address || t("activity.tx.notAvailable");
}

// ---------------------------------------------------------------- filters

/** dash-qt's date filter, without Range (U-03 D12). */
export type DateChoice = "all" | "today" | "thisWeek" | "thisMonth" | "lastMonth" | "thisYear";

export const DATE_CHOICES: { id: DateChoice; readonly title: string }[] = [
  { id: "all", get title() { return t("activity.list.dateChoices.all"); } },
  { id: "today", get title() { return t("activity.list.dateChoices.today"); } },
  { id: "thisWeek", get title() { return t("activity.list.dateChoices.thisWeek"); } },
  { id: "thisMonth", get title() { return t("activity.list.dateChoices.thisMonth"); } },
  { id: "lastMonth", get title() { return t("activity.list.dateChoices.lastMonth"); } },
  { id: "thisYear", get title() { return t("activity.list.dateChoices.thisYear"); } },
];

/** The UNIX-second bounds of a date choice in local time (weeks start on Monday, as dash-qt's);
 * `dateTo` is exclusive, as the engine's `date_to`. */
export function dateRange(choice: DateChoice, now: Date): { dateFrom?: number; dateTo?: number } {
  const s = (d: Date) => Math.floor(d.getTime() / 1000);
  const y = now.getFullYear();
  const m = now.getMonth();
  switch (choice) {
    case "all":
      return {};
    case "today":
      return { dateFrom: s(startOfDay(now)) };
    case "thisWeek":
      return { dateFrom: s(new Date(y, m, now.getDate() - ((now.getDay() + 6) % 7))) };
    case "thisMonth":
      return { dateFrom: s(new Date(y, m, 1)) };
    case "lastMonth":
      return { dateFrom: s(new Date(y, m - 1, 1)), dateTo: s(new Date(y, m, 1)) };
    case "thisYear":
      return { dateFrom: s(new Date(y, 0, 1)) };
  }
}

export type TxIcon = "received" | "sent" | "internalTransfer" | "mixing" | "mining" | "error";

export function txIcon(type: TxTypeName, status: TxStatusInfo, amount: number, purpose?: TxPurpose): TxIcon {
  if (isProblem(status)) return "error";
  if (type === "generated") return "mining";
  if (isInternal(type) || (type === "assetLock" && purpose?.kind === "shield")) return "internalTransfer";
  if (MIXING.includes(type)) return "mixing";
  return amount < 0 || (amount === 0 && type === "sendToAddress") ? "sent" : "received";
}

/** One status chip, or null when the transaction is settled ("quiet when fine"). */
export function txChip(status: TxStatusInfo): string | null {
  if (status.dropped) return t("activity.status.droppedLabel");
  switch (status.kind) {
    case "conflicted":
      return TxTitle.chipConflicted;
    case "abandoned":
      return TxTitle.chipAbandoned;
    case "notAccepted":
      return TxTitle.chipNotAccepted;
    case "immature":
    case "confirmed":
      return null;
    case "unconfirmed":
      return status.instantLocked ? TxTitle.chipInstantSend : TxTitle.chipPending;
    case "confirming":
      return status.instantLocked && !status.chainLocked ? TxTitle.chipInstantSend : null;
  }
}

/** A phone's chip (A-55): one word per state across the app. InstantSend is final, as confirmed
 * is: no chip, the list's "quiet when fine". */
export function phoneChip(chip: string | null): string | null {
  return chip === TxTitle.chipInstantSend ? null : chip;
}

/** A collapsed mixing group's chip: Pending if any row is, else InstantSend if any row is. */
export function groupChip(rows: TxRow[]): string | null {
  const chips = rows.map((row) => txChip(row.status));
  return chips.find((chip) => chip === TxTitle.chipPending) ?? chips.find((chip) => chip !== null) ?? null;
}

/** A group's total in duffs, added exactly; `null` when a member or the total is past what a
 * number holds exactly, so the group shows no total rather than a rounded one. */
export function groupAmount(rows: TxRow[]): number | null {
  if (!rows.every((row) => Number.isSafeInteger(row.amount))) return null;
  const sum = rows.reduce((total, row) => total + BigInt(row.amount), 0n);
  const max = BigInt(Number.MAX_SAFE_INTEGER);
  return sum <= max && sum >= -max ? Number(sum) : null;
}

/** The transaction failed: the chip is in the danger tone, the title secondary, the icon an error. */
export function isProblem(status: TxStatusInfo): boolean {
  return status.kind === "conflicted" || status.kind === "abandoned" || status.kind === "notAccepted";
}

export function trailingStatus(status: TxStatusInfo): string | null {
  return status.kind === "immature" ? TxTitle.locked : null;
}

/** A Core asset lock that moves the wallet's own money between its balances: a Shield; a Top Up the
 * engine says stays the wallet's own (`ownMove`: never one bound to no identity of the wallet, which may
 * fund someone else's); or a lock with no purpose that pays one of this wallet's Platform fund records
 * (Add to Platform). Any other lock is a payment, and keeps its sign. */
export function isOwnLock(row: Pick<TxRow, "txType" | "purpose" | "ownMove"> & { platformFund?: unknown }): boolean {
  if (row.txType !== "assetLock") return false;
  const kind = row.purpose?.kind;
  if (kind === "shield") return true;
  if (kind === "platformTopUp" || kind === "identityTopUp") return row.ownMove === true;
  return !row.purpose && row.platformFund !== undefined;
}

/** The type a row's icon and sign follow, the same in the list and the details sheet: a Core asset unlock no
 * record names is money that arrived (it may be someone else's payment), so it reads as received. An own
 * lock (`isOwnLock`) is a move between the wallet's own balances, as Unshield and Withdraw are: one rule for
 * every own move. A Shielded or Platform row's txid is `<source>:<kind>:<id>`, never a Core one. */
export function figureType(row: Pick<TxRow, "txid" | "txType" | "purpose" | "ownMove"> & { platformFund?: unknown }): TxTypeName {
  if (row.txType === "platformTransfer" && !row.purpose && !row.txid.includes(":")) return "recvWithAddress";
  if (isOwnLock(row)) return "platformTransfer";
  return row.txType;
}

/** What an own lock moved into the balance it went to: what arrived there where it is known (`arrived`: the
 * Shielded add or the Platform credit), else what was locked, the amount less the lock's fee. The fee is
 * under Details. */
export function lockArrived(row: Pick<TxRow, "amount" | "fee"> & { arrived?: number }): number {
  return row.arrived ?? Math.abs(row.amount) - (row.fee ?? 0);
}

/** A payment to yourself or an internal move (the icon and chip). */
export function isInternal(type: TxTypeName): boolean {
  return type === "sendToSelf" || type === "platformTransfer";
}

/** The amount a row or detail shows. A self-send shows its fee as money that left; only a pool move
 * between the wallet's own pools is shown unsigned. */
export function shownAmount(amount: number, type: TxTypeName): { duffs: number; signed: boolean } {
  return type === "platformTransfer" ? { duffs: Math.abs(amount), signed: false } : { duffs: amount, signed: true };
}

export function isMixing(type: TxTypeName): boolean {
  return MIXING.includes(type);
}

/** Collapses adjacent CoinJoin rows in a day card; callers keep table/CSV rows unchanged. A
 * conflicted, abandoned or refused row stays on its own so its warning is never folded away. */
export function groupConsecutiveMixing(rows: TxRow[]): (TxRow | MixingGroup)[] {
  const grouped: (TxRow | MixingGroup)[] = [];
  let run: TxRow[] = [];
  const flush = () => {
    if (run.length === 1) grouped.push(run[0]);
    else if (run.length > 1) grouped.push({ kind: "mixingGroup", rows: run });
    run = [];
  };
  for (const row of rows) {
    if (isMixing(row.txType) && !isProblem(row.status)) run.push(row);
    else {
      flush();
      grouped.push(row);
    }
  }
  flush();
  return grouped;
}

/** First and last twelve characters around an ellipsis when longer than 24 characters. */
export function shortAddress(address: string): string {
  return address.length > 24 ? `${address.slice(0, 12)}…${address.slice(-12)}` : address;
}

// ---------------------------------------------------------------- dates

const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate());

/** Today or Yesterday: a day whose title names it without a date (and needs no weekday beside it). */
export function relativeDay(day: Date, now: Date): "today" | "yesterday" | null {
  const that = startOfDay(day).getTime();
  if (that === startOfDay(now).getTime()) return "today";
  if (that === startOfDay(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1)).getTime()) return "yesterday";
  return null;
}

export function dayTitle(day: Date, now: Date, locale?: string): string {
  const relative = relativeDay(day, now);
  if (relative) return TxTitle[relative];
  return day.toLocaleDateString(locale, { ...(day.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }), month: "long", day: "numeric" });
}

export const weekday = (day: Date, locale?: string) => day.toLocaleDateString(locale, { weekday: "long" });

export const timeOfDay = (d: Date, locale?: string) => d.toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });

/** A notification row's one value, never a date its heading already says: the time today or under a
 * day's heading (`timeOnly`), else the day alone ("Oct 5", with the year only when it isn't this one). */
export function rowWhen(at: Date, now: Date, locale: string | undefined, timeOnly = false): string {
  if (timeOnly || at.toDateString() === now.toDateString()) return timeOfDay(at, locale);
  return at.toLocaleDateString(locale, { month: "short", day: "numeric", year: at.getFullYear() === now.getFullYear() ? undefined : "numeric" });
}

/** "Oct 6, 2026 at 1:39 AM" (UX-SPEC §5.7 detail style). */
export function detailDate(d: Date, locale?: string): string {
  const date = d.toLocaleDateString(locale, { year: "numeric", month: "short", day: "numeric" });
  return t("components.date.at", { date, time: timeOfDay(d, locale) });
}

export interface DayBucket<T> {
  /** Local midnight, or null for undated items (they go last). */
  day: Date | null;
  items: T[];
}

/** Optional chronological bounds (UNIX seconds) attached to an undated Shielded row. */
export interface TimeBounded {
  timestamp: number | null;
  notBefore?: number;
  notAfter?: number;
}

/** A history card: a calendar day, or "Date unknown" for every row whose day is not known. */
export type HistoryBucket<T> = { kind: "day"; day: Date; items: T[] } | { kind: "undated"; items: T[] };

/** The chronological groups rows are taken in: a row with bounds but no known day sits by them. */
type ChronoBucket<T> =
  | HistoryBucket<T>
  | { kind: "after"; fromDay: Date; items: T[] }
  | { kind: "before"; toDay: Date; items: T[] }
  | { kind: "between"; fromDay: Date; toDay: Date; items: T[] };

/** Groups by calendar day, newest day first, keeping the order inside a day. */
export function groupByDay<T>(items: T[], date: (item: T) => Date | null): DayBucket<T>[] {
  const order: (number | null)[] = [];
  const byDay = new Map<number | null, T[]>();
  for (const item of items) {
    const d = date(item);
    const key = d ? startOfDay(d).getTime() : null;
    if (!byDay.has(key)) {
      order.push(key);
      byDay.set(key, []);
    }
    byDay.get(key)!.push(item);
  }
  order.sort((a, b) => (a === null ? 1 : b === null ? -1 : b - a));
  return order.map((k) => ({ day: k === null ? null : new Date(k), items: byDay.get(k)! }));
}

const shortDate = (d: Date, locale?: string) => d.toLocaleDateString(locale, { year: "numeric", month: "short", day: "numeric" });

/** Groups history rows by calendar day, newest first. A row whose day is known joins that day's card: its time,
 * bounds within one day, or `after` starting today. Every other row (no time, and bounds that span days or
 * leave one open) is under one "Date unknown" card at the end, as the phone wallets have it: no heading
 * dates it. In it the rows with no bounds at all (in flight) come first, then the rest newest bound first;
 * a row's bounds are said in its details (`detailBoundDate`). */
export function groupHistoryRows<T extends TimeBounded>(items: T[], now?: Date): HistoryBucket<T>[] {
  const days: HistoryBucket<T>[] = [];
  const unbounded: T[] = [];
  const bounded: T[] = [];
  for (const b of chronoBuckets(items, now)) {
    if (b.kind === "day") days.push(b);
    else (b.kind === "undated" ? unbounded : bounded).push(...b.items);
  }
  return unbounded.length + bounded.length ? [...days, { kind: "undated", items: [...unbounded, ...bounded] }] : days;
}

function chronoBuckets<T extends TimeBounded>(items: T[], now?: Date): ChronoBucket<T>[] {
  type Entry = { bucket: ChronoBucket<T>; dayMs: number; rank: number; tieMs: number };
  const todayMs = now ? startOfDay(now).getTime() : null;
  const entries = new Map<string, Entry>();
  const add = (key: string, make: () => Entry, item: T) => {
    let entry = entries.get(key);
    if (!entry) {
      entry = make();
      entries.set(key, entry);
    }
    entry.bucket.items.push(item);
  };
  for (const item of items) {
    if (item.timestamp !== null && item.timestamp !== 0) {
      const day = startOfDay(new Date(item.timestamp * 1000));
      const ms = day.getTime();
      add(`day:${ms}`, () => ({ bucket: { kind: "day", day, items: [] }, dayMs: ms, rank: 0, tieMs: 0 }), item);
      continue;
    }
    const fromDay = item.notBefore ? startOfDay(new Date(item.notBefore * 1000)) : null;
    const toDay = item.notAfter ? startOfDay(new Date(item.notAfter * 1000)) : null;
    if (fromDay && toDay) {
      const fMs = fromDay.getTime();
      const tMs = toDay.getTime();
      if (fMs === tMs) {
        add(`day:${fMs}`, () => ({ bucket: { kind: "day", day: fromDay, items: [] }, dayMs: fMs, rank: 0, tieMs: 0 }), item);
      } else {
        const lo = fMs < tMs ? fromDay : toDay;
        const hi = fMs < tMs ? toDay : fromDay;
        add(
          `between:${lo.getTime()}:${hi.getTime()}`,
          () => ({ bucket: { kind: "between", fromDay: lo, toDay: hi, items: [] }, dayMs: hi.getTime(), rank: -1, tieMs: lo.getTime() }),
          item,
        );
      }
    } else if (fromDay) {
      const ms = fromDay.getTime();
      if (todayMs !== null && ms >= todayMs) {
        add(`day:${ms}`, () => ({ bucket: { kind: "day", day: fromDay, items: [] }, dayMs: ms, rank: 0, tieMs: 0 }), item);
      } else {
        add(`after:${ms}`, () => ({ bucket: { kind: "after", fromDay, items: [] }, dayMs: ms, rank: 1, tieMs: 0 }), item);
      }
    } else if (toDay) {
      const ms = toDay.getTime();
      add(`before:${ms}`, () => ({ bucket: { kind: "before", toDay, items: [] }, dayMs: ms, rank: -2, tieMs: 0 }), item);
    } else {
      add("undated", () => ({ bucket: { kind: "undated", items: [] }, dayMs: Number.NEGATIVE_INFINITY, rank: 0, tieMs: 0 }), item);
    }
  }
  return [...entries.values()]
    .sort((a, b) => (b.dayMs !== a.dayMs ? b.dayMs - a.dayMs : b.rank !== a.rank ? b.rank - a.rank : b.tieMs - a.tieMs))
    .map((e) => e.bucket);
}

/** Stable React key for a history group card. */
export function historyBucketKey(b: HistoryBucket<unknown>): string {
  return b.kind === "day" ? `day:${b.day.getTime()}` : "undated";
}

/** Heading text for a history group card. */
export function historyBucketTitle(b: HistoryBucket<unknown>, now: Date, locale?: string): string {
  return b.kind === "day" ? dayTitle(b.day, now, locale) : t("components.history.undated");
}

/** Honest time-window caption for an undated row in its details sheet, or `null` when unbounded. */
export function detailBoundDate(row: Pick<TimeBounded, "notBefore" | "notAfter">, locale?: string): string | null {
  const from = row.notBefore ? new Date(row.notBefore * 1000) : null;
  const to = row.notAfter ? new Date(row.notAfter * 1000) : null;
  if (from && to) {
    if (startOfDay(from).getTime() === startOfDay(to).getTime()) {
      const fromTime = timeOfDay(from, locale);
      const toTime = timeOfDay(to, locale);
      return fromTime === toTime ? detailDate(from, locale) : t("components.date.betweenOnDay", { date: shortDate(from, locale), from: fromTime, to: toTime });
    }
    return t("components.date.between", { from: detailDate(from, locale), to: detailDate(to, locale) });
  }
  if (from) return t("components.date.after", { date: detailDate(from, locale) });
  if (to) return t("components.date.before", { date: detailDate(to, locale) });
  return null;
}

export const rowDate = (row: Pick<TxRow, "timestamp">) => (row.timestamp ? new Date(row.timestamp * 1000) : null);

/** The newest rows whose day cards show at most `count` items, a run of adjacent mixing rows
 * counting as one item: Home's recent list fills its rows after grouping, not before. Unbounded
 * undated (in-flight) rows sort as the newest, so they are taken first though their card shows last. */
export function firstShownRows<T extends TxRow & TimeBounded>(rows: T[], count: number, now?: Date): T[] {
  const shown: T[] = [];
  let items = 0;
  const buckets = chronoBuckets(rows, now);
  for (const bucket of [...buckets.filter((b) => b.kind === "undated"), ...buckets.filter((b) => b.kind !== "undated")])
    for (const item of groupConsecutiveMixing(bucket.items)) {
      if (items === count) return shown;
      shown.push(...("kind" in item ? (item.rows as T[]) : [item as T]));
      items += 1;
    }
  return shown;
}
