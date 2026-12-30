// Activity rows of the other balances: Platform-address activity (lane E2's `platform_activity`) and
// the shielded account's (lane E1's `shielded_history`). The engine's history knows Core
// transactions only, so these are synthetic `TxRow`s, told apart by their `platform:` or
// `shielded:` txid (`<source>:<kind>:<id>`), shown in List mode among the Core rows by date with a
// source tag. They open their own details sheet, built from the activity record (they have no Core
// transaction), and CSV export stays the Core history.

import { createElement } from "react";
import type { GiftCardPayment, DexOrder, TxRow, PendingDispatch, PendingPlatformFund, PendingShield, PlatformActivity, ShieldedActivity, ShieldedStatus, TxPurpose } from "../api/generated/types";
import { creditsToDuffs } from "../api/pending";
import type { RowDecor } from "../components/history";
import { AssetIcon } from "../dex/AssetIcon";
import { dexOrderRowTitle, normalizeDexTxid } from "../dex/link";
import { GiftLogo } from "./GiftLogo";
import { isolated } from "../format/amount";
import { contactHandle, contactName, figureType, isProblem, lockArrived, shownAmount, TxTitle, UNSHIELD_LABEL } from "../format/tx";
import { t } from "../i18n";
import { pendingDispatchLabel } from "../transfer/dispatch";
import { finishableFunds } from "../transfer/pendingFinish";

export type RowSource = "platform" | "shielded";
export type ActivityRow = TxRow & {
  platformFund?: PlatformActivity;
  pendingDispatch?: PendingDispatch;
  /** Earliest possible time (UNIX seconds) for an undated Shielded row. */
  notBefore?: number;
  /** Latest possible time (UNIX seconds) for an undated Shielded row. */
  notAfter?: number;
  /** A Shielded spend whose cost is not known: a scan found it moved only change, and its fee is underivable
   * from scan data (the library's `ShieldedSpend`, `fee: None`). Its amount is 0 only for want of one. */
  amountUnknown?: true;
  /** Credits that came to less than one duff: the row's amount is 0 only because duffs cannot hold it. */
  belowDuff?: true;
  /** An own lock's: what arrived where it went (the Shielded add paired with it, or its Platform credit). */
  arrived?: number;
  /** `arrived` is Platform's estimate of the credit, not its exact figure. */
  arrivedEstimated?: true;
  /** An own lock's: what arrived is still being read, or no record says it. Its row shows no amount. */
  arrivalGap?: ArrivalGap;
  /** A Shielded add's: the Core asset lock that paid for it, when Shielded's own records link them. */
  coreTxid?: string;
};

export type ArrivalGap = "reading" | "unknown";

/** Which reads of the records that say what arrived have not answered yet, the locks still on their way, and the new
 * ones that a read begun after they were listed did not name. */
export interface ArrivalReads {
  platform: boolean;
  shielded: boolean;
  onTheWay: (txid: string) => boolean;
  unnamed: (txid: string) => boolean;
}

const ARRIVALS_READ: ArrivalReads = { platform: false, shielded: false, onTheWay: () => false, unnamed: () => false };

/** Not settled on the network yet: a lock this new may be made after the reads that would name it on its way. */
export const isNewLock = (row: TxRow): boolean => row.txType === "assetLock" && (row.status.kind === "unconfirmed" || row.status.kind === "confirming");

/** Whether what `row` brought to the wallet's other balance can't be told: `reading` until the reads that may say
 * it answer, and while a new lock waits for a read begun after it was listed; `unknown` when they answered without
 * it. The amount sent is never shown in its place. None for a lock known to be on its way, one that failed, and an
 * identity's top-up, whose credit no record here holds. */
export function arrivalGap(row: ActivityRow, reads: ArrivalReads): ArrivalGap | undefined {
  if (row.txType !== "assetLock" || row.amount >= 0 || row.arrived !== undefined) return undefined;
  if (isProblem(row.status) || row.status.dropped || row.platformFund?.state === "pending" || reads.onTheWay(row.txid)) return undefined;
  const waits = isNewLock(row) && !reads.unnamed(row.txid);
  if (row.purpose?.kind === "shield") return reads.shielded || waits ? "reading" : "unknown";
  if (row.purpose?.kind === "platformTopUp" && row.ownMove) return reads.platform || waits ? "reading" : "unknown";
  // Nothing names it yet: a read still out may name it an own move.
  return !row.purpose && (reads.platform || reads.shielded) ? "reading" : undefined;
}

/** A row's figure, in `fmt`'s amounts, and the duffs its value is read at: the same rule for the list
 * and the table. A row worth less than one duff reads "< " one duff (its value "< $0.01"), never a zero
 * nor exactly one duff; the short form, where one duff is below the decimals it keeps, already
 * writes that bound itself. */
export function rowFigure(row: TxRow, fmt: (duffs: number, signed: boolean) => string): { text: string; duffs: number; below: boolean } {
  if ((row as ActivityRow).belowDuff) {
    const one = fmt(1, false);
    return { text: one.includes("<") ? one : isolated(`< ${one}`), duffs: 1, below: true };
  }
  const type = figureType(row);
  const ownLock = row.txType === "assetLock" && type === "platformTransfer";
  const shown = shownAmount(ownLock ? lockArrived(row) : row.amount, type);
  const text = fmt(shown.duffs, shown.signed);
  return { text: ownLock && (row as ActivityRow).arrivedEstimated ? `≈ ${text}` : text, duffs: shown.duffs, below: false };
}

/** The chip of a row by its source: the balance's own name. */
export const sourceTag = (source: RowSource): string => t(`transfer.pools.${source}`);

export const SourceRowText = {
  get platformIncoming() {
    return t("activity.sourceRow.platformIncoming");
  },
  get platformOutgoing() {
    return t("activity.sourceRow.platformOutgoing");
  },
  get moveToCore() {
    return TxTitle.withdraw;
  },
  get platformSend() {
    return t("activity.sourceRow.platformSend");
  },
  /** A top-up of the wallet's own identity paid from the Platform addresses. */
  get toIdentity() {
    return TxTitle.topUp;
  },
  /** "Add from Dash wallet": the lock of the Core coins and what Platform added for it. */
  get fromCore() {
    return TxTitle.topUp;
  },
  /** An unshield to this wallet's own Platform address, seen from the address (C-routes D-C1). */
  get fromShielded() {
    return TxTitle.unshield;
  },
  /** A move of the Platform addresses' credits into this wallet's own Shielded balance. */
  get toShielded() {
    return TxTitle.shield;
  },
  /** The value left on a transfer to Shielded that Platform refused, recovered to the Platform balance. */
  get recovered() {
    return t("activity.sourceRow.recovered");
  },
  /** What Platform returned to this wallet's Platform address when it could not create the
   * identity a username paid from Shielded (C-funding F12). */
  get registrationRefund() {
    return t("activity.sourceRow.registrationRefund");
  },
  /** A move the engine superseded with a retry: neither a loss nor a completed move. */
  get replaced() {
    return t("activity.sourceRow.replaced");
  },
  /** A move, send or top-up that failed by height but may still execute: not "Not accepted". */
  get mayLand() {
    return t("activity.sourceRow.mayLand");
  },
  /** A Shielded spend a scan found whose cost (its fee) it cannot know: never a "0.00". */
  get amountUnknown() {
    return t("activity.sourceRow.amountUnknown");
  },
  get shieldedAdd() {
    return TxTitle.shield;
  },
  get shieldedToPlatform() {
    return TxTitle.unshield;
  },
  get shieldedSentToPlatform() {
    return t("activity.sourceRow.shieldedSentToPlatform");
  },
  get shieldedReceived() {
    return t("activity.sourceRow.shieldedReceived");
  },
  get shieldedSent() {
    return t("activity.sourceRow.shieldedSent");
  },
  get shieldedPaid() {
    return t("activity.sourceRow.shieldedPaid");
  },
  /** What a scan rebuilt of a move's change, with only a time range (the engine's residual). */
  get shieldedChange() {
    return t("activity.sourceRow.shieldedChange");
  },
  /** A payment to a DashPay contact from the Platform balance (C-funding P10). */
  get contactPayment() {
    return t("activity.sourceRow.contactPayment");
  },
  /** The cancel of a held move to the Dash wallet: a send to the wallet's own Platform address. */
  get cancelMove() {
    return t("activity.sourceRow.cancelMove");
  },
  /** The cancel of a held contact payment from Platform. */
  get cancelPayment() {
    return t("activity.sourceRow.cancelPayment");
  },
};

const REPLACED = ":replaced";
const MAY_LAND = ":mayland";
const SETTLED_UNKNOWN = ":unknown";

/** A Platform move the engine replaced with a retry: it carries no amount and is never a loss. */
export const isReplacedRow = (row: Pick<TxRow, "txid">): boolean => row.txid.endsWith(REPLACED);

/** A failed Platform move or send, or a Shielded spend Platform refused whose funds stay held, that
 * may still execute: shown as unconfirmed, never as a problem. */
export const isMayLandRow = (row: Pick<TxRow, "txid">): boolean => row.txid.endsWith(MAY_LAND);

/** A row of a group that settled with no evidence of which member went through: only the newest
 * (done) carries the group's debit, so Activity never counts it twice. */
export const isSettledUnknownRow = (row: Pick<TxRow, "txid">): boolean => row.txid.endsWith(SETTLED_UNKNOWN);

const SETTLED_KEYS = {
  transfer: { title: "transfer.status.settledUnknown.title", text: "transfer.status.settledUnknown.text" },
  pay: { title: "pay.status.settledUnknown.title", text: "pay.status.settledUnknown.text" },
  topUp: { title: "dashpay.topUp.status.settledUnknown.title", text: "dashpay.topUp.status.settledUnknown.text" },
} as const;

/** A settled-unknown row's title and text, by its kind: a payment, a top-up, else a move. */
export function settledUnknownText(row: Pick<TxRow, "txid">): { title: string; text: string } {
  const kind = row.txid.split(":")[1];
  const keys = kind === "send" || kind === "contactPayment" ? SETTLED_KEYS.pay : kind === "toIdentity" ? SETTLED_KEYS.topUp : SETTLED_KEYS.transfer;
  return { title: t(keys.title), text: t(keys.text) };
}

/** The source of a synthetic row; `null` for a Core transaction. */
export function rowSource(row: Pick<TxRow, "txid">): RowSource | null {
  return row.txid.startsWith("platform:") ? "platform" : row.txid.startsWith("shielded:") ? "shielded" : null;
}

const statusOf = (kind: TxRow["status"]["kind"]): TxRow["status"] => ({ kind, confirmations: kind === "confirmed" ? 1 : 0, instantLocked: false, chainLocked: false, maturesIn: null });

const base = (txid: string, status: TxRow["status"], timestamp: number | null, amount: number): TxRow => ({
  txid,
  recordIndex: 0,
  txType: "other",
  category: "other",
  status,
  timestamp,
  blockHeight: null,
  amount,
  fee: null,
  address: null,
  label: null,
  countsTowardBalance: false,
  involvesWatchOnly: false,
});

/** The kind a row's txid carries: a cancel's names what it cancels (`all`: the activity it is in;
 * a cancel of a row no longer listed reads as a move's). */
function rowKind(a: PlatformActivity, all: readonly PlatformActivity[] | null | undefined): string {
  if (!a.cancels) return a.kind;
  return all?.find((b) => b.id === a.cancels)?.kind === "contactPayment" ? "cancelPayment" : "cancelMove";
}

/** A Platform-address activity row as a history row. A move shows what arrives in the Dash wallet
 * (an internal move: no sign); a send pays its recipient (`to`); a failed one is the "not accepted"
 * problem row, unless it may still execute (`mayLand`): that one is unconfirmed, with its amount. A
 * cancel is a send to the wallet's own address: its amount out, what arrives an incoming row. `all`:
 * the activity the row is in, which names what a cancel cancels. */
export function platformRow(a: PlatformActivity, all?: readonly PlatformActivity[] | null): ActivityRow {
  const move = a.kind === "moveToCore";
  // A move into the wallet's own Shielded balance is internal too: no sign.
  const internal = move || a.kind === "toShielded";
  const unknown = a.winnerKnown === false;
  const replaced = a.state === "replaced" && !unknown;
  // What a fund, an unshield, a recover or a registration refund adds to the Platform addresses reads as a receipt there.
  const received = a.kind === "incoming" || a.kind === "fromCore" || a.kind === "fromShielded" || a.kind === "recovered" || a.kind === "registrationRefund";
  // A move with no proved arrival shows what left (`credits`), never an amount that "arrives".
  const amount = replaced || (unknown && a.state !== "done") ? 0 : move ? (a.expectedDuffs ?? creditsToDuffs(a.credits)) : creditsToDuffs(a.credits);
  const topUp = a.kind === "toIdentity";
  const paid = a.kind === "outgoing" || a.kind === "send" || a.kind === "contactPayment" || topUp;
  const mayLand = !unknown && a.state === "failed" && a.mayLand && (internal || a.kind === "send" || a.kind === "contactPayment" || topUp);
  const kind = a.state === "done" || replaced || unknown ? "confirmed" : a.state === "pending" || mayLand ? "unconfirmed" : "notAccepted";
  return {
    ...base(`platform:${rowKind(a, all)}:${a.id}${unknown ? SETTLED_UNKNOWN : replaced ? REPLACED : mayLand ? MAY_LAND : ""}`, statusOf(kind), a.at, paid && amount !== 0 ? -amount : amount),
    txType: internal ? "platformTransfer" : received ? "recvWithAddress" : "sendToAddress",
    category: internal ? "platform" : received ? "received" : "sent",
    ...(isPlatformFund(a) ? { platformFund: a } : {}),
    address: internal || a.kind === "send" || a.kind === "contactPayment" ? a.to : a.address,
    ...(a.state === "pending" && !unknown && (move || a.kind === "fromCore" || a.kind === "fromShielded") ? { pendingDispatch: a.pendingDispatch ?? "queued" } : {}),
    ...(a.contact ? { counterparty: a.contact } : {}),
    ...(amount === 0 && !replaced && !unknown && creditsToDuffs(a.credits) === 0 && BigInt(a.credits) > 0n ? { belowDuff: true as const } : {}),
  };
}

/** The username a payment to a Shielded address was sent to, which names it as a contact payment is named, never the address. */
export const paidUserOf = (a: Pick<ShieldedActivity, "kind" | "contact">) => (a.kind === "sent" ? a.contact : undefined);

/** A shielded activity row as a history row. Adding to the pool is an internal move (no sign). An
 * `unshield` pays a Platform address and a `withdrawal` a Dash address (E1's contract): each is a
 * payment out unless the engine says it is a self-transfer (a withdrawal it can't name the address
 * of reads as the move to the Dash wallet it was before Pay could send one); the rest are received or paid. A
 * spend the engine holds open (`refusal: held`: refused, or its outcome not known yet), or with no refusal whose
 * notes are held (`held`, the status's `heldSpends`), may still go through: unconfirmed, with its
 * amount, never "Not accepted". A released refusal reads as released whatever `held` says. A payment out that was not refused
 * shows what left the balance, its fee included, as a Core payment does (issue 1725). */
export function shieldedRow(a: ShieldedActivity, held?: ReadonlySet<string>): ActivityRow {
  // A send to the wallet's own shielded address: only its fee left the balance (issue 1963).
  const toSelf = a.kind === "sent" && a.direction === "selfTransfer";
  const internal = !toSelf && (a.kind === "shield" || a.kind === "shieldFromCore" || (a.kind === "withdrawal" && a.counterparty === null) || a.direction === "selfTransfer");
  const received = a.direction === "in";
  // The engine's refusal reads the library's holds with the journal, and a release is final: it
  // outranks the status's `heldSpends`, which may be from an earlier read.
  const failedSpend = a.status === "failed" && a.direction !== "in" && a.kind !== "shield" && a.kind !== "shieldFromCore";
  const mayLand = a.status !== "confirmed" && (a.refusal ? a.refusal === "held" : (held?.has(a.id) ?? failedSpend));
  const kind = a.status === "confirmed" ? "confirmed" : a.status === "failed" && !mayLand ? "notAccepted" : "unconfirmed";
  const withFee = a.direction === "out" && !internal && kind !== "notAccepted" && a.feeCredits !== null;
  const paidUser = paidUserOf(a);
  const amount = toSelf
    ? kind === "notAccepted" || a.feeCredits === null
      ? 0
      : creditsToDuffs(a.feeCredits)
    : creditsToDuffs((withFee ? BigInt(a.credits) + BigInt(a.feeCredits!) : BigInt(a.credits)).toString());
  return {
    ...base(`shielded:${a.kind}:${a.id}${mayLand ? MAY_LAND : ""}`, statusOf(kind), a.createdAt, a.direction === "out" ? -amount : toSelf ? -amount || 0 : amount),
    blockHeight: a.blockHeight,
    txType: toSelf ? "sendToSelf" : internal ? "platformTransfer" : received ? "recvWithAddress" : "sendToAddress",
    category: internal ? "platform" : received ? "received" : "sent",
    address: paidUser ? null : a.counterparty,
    label: a.memo,
    ...(paidUser ? { counterparty: paidUser } : {}),
    ...(a.status === "pending" && !mayLand && (internal || a.kind === "sent" || a.kind === "unshield" || a.kind === "withdrawal") ? { pendingDispatch: a.pendingDispatch ?? "queued" } : {}),
    ...(a.notBefore !== undefined ? { notBefore: a.notBefore } : {}),
    ...(a.notAfter !== undefined ? { notAfter: a.notAfter } : {}),
    ...(a.kind === "spend" && a.direction === "out" && BigInt(a.credits) === 0n && a.feeCredits === null ? { amountUnknown: true as const } : {}),
    ...(amount === 0 && !toSelf && BigInt(a.credits) > 0n ? { belowDuff: true as const } : {}),
    ...(a.kind === "shieldFromCore" && a.coreTxid ? { coreTxid: a.coreTxid } : {}),
  };
}

/** The held history ids, or `undefined` while Shielded status is unread. */
export const heldActivities = (status: ShieldedStatus | null | undefined): ReadonlySet<string> | undefined =>
  status ? new Set(status.heldSpends.map((h) => h.activityId)) : undefined;

export type SourceRecord =
  | { source: "platform"; row: ActivityRow; record: PlatformActivity }
  | { source: "shielded"; row: ActivityRow; record: ShieldedActivity };

/** A row's txid without its state suffix: a move that is replaced or may still land while its
 * details are open is still the same record. */
const recordKey = (txid: string) => txid.replace(/:(replaced|mayland|unknown)$/, "");

/** The activity record a synthetic row was made from, by its txid; `null` for a Core txid or a
 * record no longer in the read. `held`: the Shielded spends whose notes are held. */
export function findSourceRecord(txid: string, platform: readonly PlatformActivity[] | null | undefined, shielded: readonly ShieldedActivity[] | null | undefined, held?: ReadonlySet<string>): SourceRecord | null {
  const key = recordKey(txid);
  const source = rowSource({ txid });
  if (source === "platform") {
    const record = platform?.find((a) => recordKey(platformRow(a, platform).txid) === key);
    return record ? { source, row: platformRow(record, platform), record } : null;
  }
  if (source === "shielded") {
    const record = shielded?.find((a) => recordKey(shieldedRow(a).txid) === key);
    return record ? { source, row: shieldedRow(record, held), record } : null;
  }
  return null;
}

export function activityRowTitle(row: ActivityRow): string {
  return row.pendingDispatch ? pendingDispatchLabel(row.pendingDispatch) : sourceRowTitle(row);
}

export function sourceRowTitle(row: TxRow): string {
  const kind = row.txid.split(":")[1];
  if (rowSource(row) === "platform")
    return isSettledUnknownRow(row) ? settledUnknownText(row).title : kind === "moveToCore" ? SourceRowText.moveToCore : kind === "contactPayment" ? SourceRowText.contactPayment : kind === "cancelMove" ? SourceRowText.cancelMove : kind === "cancelPayment" ? SourceRowText.cancelPayment : kind === "send" ? SourceRowText.platformSend : kind === "toIdentity" ? SourceRowText.toIdentity : kind === "fromCore" ? SourceRowText.fromCore : kind === "recovered" ? SourceRowText.recovered : kind === "fromShielded" ? SourceRowText.fromShielded : kind === "toShielded" ? SourceRowText.toShielded : kind === "registrationRefund" ? SourceRowText.registrationRefund : kind === "incoming" ? SourceRowText.platformIncoming : SourceRowText.platformOutgoing;
  switch (kind) {
    case "shield":
    case "shieldFromCore":
      return SourceRowText.shieldedAdd;
    case "unshield":
      return row.category === "platform" ? SourceRowText.shieldedToPlatform : SourceRowText.shieldedSentToPlatform;
    case "withdrawal":
      return row.category === "platform" ? TxTitle.unshield : SourceRowText.shieldedSent;
    case "received":
      return SourceRowText.shieldedReceived;
    case "sent":
      return row.txType === "sendToSelf" ? TxTitle.sentToYourself : SourceRowText.shieldedSent;
    case "identityTopUp":
      return SourceRowText.toIdentity;
    case "spend":
      // A spend to the wallet's own Shielded balance comes only from a scan's rebuilt residual: a move's change.
      if (row.category === "platform") return SourceRowText.shieldedChange;
      return row.amount > 0 ? SourceRowText.shieldedReceived : SourceRowText.shieldedPaid;
    default:
      // A spend a scan found reads by its direction: what came in is received, never "paid".
      return row.amount > 0 ? SourceRowText.shieldedReceived : SourceRowText.shieldedPaid;
  }
}

export interface SourceFilter {
  dateFrom?: number;
  /** Exclusive. */
  dateTo?: number;
  minAmount?: number;
}

/** The `extra` rows the date range and minimum amount keep, as the engine applies them to Core
 * rows (an unbounded row without a time is dropped by a date range; a row bounded on both ends
 * stays when its whole window lies inside the range). */
export function filterExtra(extra: ActivityRow[], filter: SourceFilter): ActivityRow[] {
  const dated = filter.dateFrom !== undefined || filter.dateTo !== undefined;
  return extra.filter((r) => {
    const inDate =
      r.timestamp !== null
        ? (filter.dateFrom === undefined || r.timestamp >= filter.dateFrom) && (filter.dateTo === undefined || r.timestamp < filter.dateTo)
        : !dated ||
          (r.notBefore !== undefined &&
            r.notAfter !== undefined &&
            (filter.dateFrom === undefined || r.notBefore >= filter.dateFrom) &&
            (filter.dateTo === undefined || r.notAfter < filter.dateTo));
    return inDate && (filter.minAmount === undefined || Math.abs(r.amount) >= filter.minAmount);
  });
}

const sameLocalDay = (a: number, b: number) => {
  const da = new Date(a * 1000);
  const db = new Date(b * 1000);
  return da.getFullYear() === db.getFullYear() && da.getMonth() === db.getMonth() && da.getDate() === db.getDate();
};

/** Newest first; a bounded undated row sorts in the same position its group card renders
 * (multi-day windows sit immediately below `notAfter`, same-day windows sit between their bounds
 * inside that day), and an unbounded row (a fresh arrival) is the newest, as the engine sorts it. */
const at = (r: ActivityRow) => {
  if (r.timestamp !== null) return r.timestamp;
  if (r.notBefore !== undefined && r.notAfter !== undefined) {
    return sameLocalDay(r.notBefore, r.notAfter) ? (r.notBefore + r.notAfter) / 2 : r.notAfter - 0.5;
  }
  if (r.notBefore !== undefined) return r.notBefore + 0.5;
  if (r.notAfter !== undefined) return r.notAfter - 0.5;
  return Number.POSITIVE_INFINITY;
};
const newestFirst = (a: ActivityRow, b: ActivityRow) => (at(a) === at(b) ? 0 : at(b) > at(a) ? 1 : -1);

const isSyntheticWithdrawal = (r: TxRow): boolean =>
  r.txid.startsWith("shielded:withdrawal:") || r.txid.startsWith("platform:moveToCore:");

/** The Platform fund record of a Core asset lock that adds to the wallet's own Platform addresses: a lock nothing
 * names, or one the engine names an own Platform top-up ("Add from Dash wallet"). */
export function platformFundId(row: TxRow): string | null {
  const own = !row.purpose || (row.purpose.kind === "platformTopUp" && row.ownMove === true);
  return row.txType === "assetLock" && own && row.amount < 0 ? `fund-${row.txid}` : null;
}

export function isPlatformFund(record: PlatformActivity): boolean {
  return record.kind === "fromCore" && (record.state === "done" || record.state === "pending");
}

function pairPlatformFunds(rows: ActivityRow[], extra: ActivityRow[]) {
  const funds = new Map<string, PlatformActivity>();
  for (const row of extra) {
    if (row.platformFund) funds.set(row.platformFund.id, row.platformFund);
  }
  if (!funds.size) return { core: rows, extra };
  const core = rows.map((row) => {
    const id = platformFundId(row);
    const fund = id && funds.get(id);
    if (!fund) return row;
    funds.delete(fund.id);
    if (fund.state !== "done") return { ...row, platformFund: fund };
    return { ...row, platformFund: fund, arrived: creditsToDuffs(fund.credits), ...(fund.estimated ? { arrivedEstimated: true as const } : {}) };
  });
  return { core, extra: extra.filter((row) => !row.platformFund || funds.has(row.platformFund.id)) };
}

/** `keys`: the extra row's and the Core row's txids, which break a tie in time the same way in every view, whatever
 * the order of the rows it lists. */
type Pair = { extraIdx: number; coreIdx: number; delta: number; keys?: readonly [string, string] };

const byKey = (a: Pair, b: Pair): number => {
  if (!a.keys || !b.keys) return 0;
  const [ae, ac] = a.keys;
  const [be, bc] = b.keys;
  return ae < be ? -1 : ae > be ? 1 : ac < bc ? -1 : ac > bc ? 1 : 0;
};

/** One closest-in-time pairing of `extra` rows with Core rows: each Core row's paired extra row, by index. */
function matchPairs(pairs: Pair[]): Map<number, number> {
  pairs.sort((a, b) => a.delta - b.delta || byKey(a, b) || a.extraIdx - b.extraIdx || a.coreIdx - b.coreIdx);
  const matchedExtra = new Set<number>();
  const byCore = new Map<number, number>();
  for (const p of pairs) {
    if (matchedExtra.has(p.extraIdx) || byCore.has(p.coreIdx)) continue;
    matchedExtra.add(p.extraIdx);
    byCore.set(p.coreIdx, p.extraIdx);
  }
  return byCore;
}

/** Drops each `extra` row a Core row is paired with. */
function dropPaired(extra: ActivityRow[], pairs: Pair[]): ActivityRow[] {
  if (pairs.length === 0) return extra;
  const matched = new Set(matchPairs(pairs).values());
  return matched.size === 0 ? extra : extra.filter((_, idx) => !matched.has(idx));
}

/** The most a Shielded add's Core asset lock pays beyond the amount added: the fixed pool fee and the lock's own fee. */
const SHIELD_FEES_MAX = 1_000_000;
/** How long before and after its lock an add may be recorded (a lock can be finished later). */
const SHIELD_BEFORE_LOCK_SECS = 600;
const SHIELD_AFTER_LOCK_SECS = 86_400;
/** A pairing with no time on either side goes after every timed one. */
const UNTIMED = Number.MAX_SAFE_INTEGER;

/** Drops confirmed Shielded adds from Core whose Core asset lock is listed: the lock Shielded links the
 * add to (`coreTxid`), else, for an add no link names, a lock no add links to that covers the amount
 * added plus at most `SHIELD_FEES_MAX`, the add recorded in the lock's window, closest in time first
 * (issue 1718). What each lock added, by its index in `coreRows`, is `arrived`. `competing`: the wallet's
 * other Shield locks, which an add may pair with instead, so every view and the details sheet pair alike;
 * an add paired with one of them stays. `pairUnlinked` false (the other locks not all read): an add no link
 * names pairs with no lock, so no lock shows another's add, and one each listed lock may have made is not
 * listed apart from it. */
function dedupeCoreShields(coreRows: readonly TxRow[], extra: ActivityRow[], competing: readonly TxRow[] = [], pairUnlinked = true): { extra: ActivityRow[]; arrived: Map<number, number> } {
  const none = { extra, arrived: new Map<number, number>() };
  if (extra.length === 0) return none;
  const payments = new Set(coreRows.flatMap((row) => row.txType === "assetLock" && row.purpose?.kind === "shieldPayment" && row.purpose.activityId ? [row.purpose.activityId] : []));
  if (payments.size) extra = extra.filter((row) => {
    const [source, kind, id] = row.txid.split(":");
    return source !== "shielded" || (kind !== "sent" && kind !== "shieldFromCore") || !payments.has(id);
  });
  const shield = (r: TxRow) => r.txType === "assetLock" && r.purpose?.kind === "shield" && r.amount < 0;
  const listed = coreRows.flatMap((r, idx) => (shield(r) ? [{ idx, txid: r.txid, locked: -r.amount, timestamp: r.timestamp }] : []));
  if (listed.length === 0) return { ...none, extra };
  const seen = new Set(listed.map((l) => l.txid));
  const others = competing.filter((r) => shield(r) && !seen.has(r.txid) && seen.add(r.txid));
  const locks = [...listed, ...others.map((r, i) => ({ idx: -1 - i, txid: r.txid, locked: -r.amount, timestamp: r.timestamp }))];
  const adds = (r: ActivityRow) => r.txid.startsWith("shielded:shieldFromCore:") && r.status.kind === "confirmed" && r.amount > 0;
  // An add Shielded links to its lock pairs with that lock; amount and time pair only what no link names.
  const linked = new Set(extra.flatMap((r) => (r.txid.startsWith("shielded:shieldFromCore:") && r.coreTxid ? [r.coreTxid] : [])));
  const byCore = new Map<number, number>();
  extra.forEach((r, extraIdx) => {
    const lock = adds(r) && r.coreTxid ? locks.find((l) => l.txid === r.coreTxid) : undefined;
    if (lock && !byCore.has(lock.idx)) byCore.set(lock.idx, extraIdx);
  });
  const pairs: Pair[] = [];
  extra.forEach((r, extraIdx) => {
    if (!adds(r) || r.coreTxid) return;
    for (const lock of locks) {
      if (linked.has(lock.txid)) continue;
      const fees = lock.locked - r.amount;
      if (fees < 0 || fees > SHIELD_FEES_MAX) continue;
      const timed = lock.timestamp !== null && r.timestamp !== null;
      if (timed && (r.timestamp! < lock.timestamp! - SHIELD_BEFORE_LOCK_SECS || r.timestamp! > lock.timestamp! + SHIELD_AFTER_LOCK_SECS)) continue;
      pairs.push({ extraIdx, coreIdx: lock.idx, delta: timed ? Math.abs(r.timestamp! - lock.timestamp!) : UNTIMED, keys: [r.txid, lock.txid] });
    }
  });
  const unpaired = new Set<number>();
  if (!pairUnlinked) for (const idx of matchPairs(pairs.filter((p) => p.coreIdx >= 0)).values()) unpaired.add(idx);
  else if (pairs.length) for (const [core, idx] of matchPairs(pairs)) byCore.set(core, idx);
  for (const core of [...byCore.keys()]) if (core < 0) byCore.delete(core);
  if (byCore.size === 0 && unpaired.size === 0) return { ...none, extra };
  const matched = new Set([...byCore.values(), ...unpaired]);
  return { extra: extra.filter((_, idx) => !matched.has(idx)), arrived: new Map([...byCore].map(([core, idx]) => [core, extra[idx].amount])) };
}

/** What a Shield lock added to Shielded, from Shielded's own adds (`legs`), as History pairs them against the
 * same `competing` locks. */
export function shieldArrived(lock: TxRow, legs: ActivityRow[], competing: readonly TxRow[] = [], pairUnlinked = true): number | undefined {
  return dedupeCoreShields([lock], legs, competing, pairUnlinked).arrived.get(0);
}

/** What an own lock added where it went, for its details heading, as its History row says: a done Platform fund's
 * credit, else, for a lock named a Shield (by the engine or by Shielded's scan: `named`), its Shielded add. */
export function detailArrived(named: TxRow | undefined, fund: PlatformActivity | undefined, legs: readonly ShieldedActivity[] | null | undefined, competing: readonly TxRow[] = [], pairUnlinked = true): number | undefined {
  if (fund?.state === "done") return creditsToDuffs(fund.credits);
  if (!named || named.purpose?.kind !== "shield" || !legs) return undefined;
  return shieldArrived(named, legs.map((a) => shieldedRow(a)), competing, pairUnlinked);
}

/** Drops the Platform and Shielded withdrawals whose Core payout is listed. Naming the payout is
 * `payoutNames`'s, under stricter rules. */
function dedupePayouts(coreRows: readonly TxRow[], extra: ActivityRow[]): ActivityRow[] {
  return dropPaired(extra, payoutPairs(coreRows, extra));
}

/** How long before a withdrawal was recorded its payout's block time may read: a block's time may run behind
 * the device's clock (the engine's `UNLOCK_BEFORE_SECS`). */
const PAYOUT_BEFORE_SECS = 7_200;
/** How long after a withdrawal its payout may arrive and still be named by it. Platform pays withdrawals out in
 * batches, which take minutes, and its daily withdrawal limit can hold one to the next day; a later payout keeps
 * the engine's name ("Received"). */
const PAYOUT_AFTER_SECS = 86_400;

/** The name each Core asset unlock the engine names no move for takes from the Platform move to the Dash wallet it
 * pays out, by txid. One rule for every list and the details sheet.
 *
 * A move names an unlock only on an exact match: its recorded payout (`expectedDuffs`, Platform's own conversion of
 * the withdrawal, which is what Platform pays), to the duff, to the move's address, both timed, the unlock from 2 h
 * before to 24 h after the move. It names nothing when another unlock to that address could be that payout (an
 * untimed one too), or when another withdrawal (a Platform move or a Shielded withdrawal with no recorded Dash txid,
 * timed or not) could have paid that unlock. A move with no recorded payout (a cancel group's) names nothing, and so
 * does a Shielded withdrawal: its exact link is the Dash txid it records (`withShieldedLegs`). `unlocks` is every
 * Core unlock that pays the wallet; `complete` false (a read that stopped short) names nothing. */
export function payoutNames(unlocks: readonly TxRow[], complete: boolean, platform: readonly PlatformActivity[], shielded: readonly ShieldedActivity[]): Map<string, TxPurpose> {
  const names = new Map<string, TxPurpose>();
  if (!complete) return names;
  const withdrawals = [
    ...platform.filter((a) => a.kind === "moveToCore").map((a) => ({ row: platformRow(a, platform), pays: a.state === "done" ? a.expectedDuffs : null })),
    ...shielded.filter((a) => a.kind === "withdrawal" && !a.coreTxid).map((a) => ({ row: shieldedRow(a), pays: null })),
  ].filter(({ row }) => isSyntheticWithdrawal(row) && row.status.kind !== "notAccepted" && row.address);
  const toWallet = unlocks.filter((r) => r.txType === "platformTransfer" && r.amount > 0 && r.address);
  const inWindow = (w: TxRow, c: TxRow) => !w.timestamp || !c.timestamp || (c.timestamp >= w.timestamp - PAYOUT_BEFORE_SECS && c.timestamp <= w.timestamp + PAYOUT_AFTER_SECS);
  const mayPay = (w: TxRow, c: TxRow) => {
    const expected = Math.abs(w.amount);
    const min = Math.min(Math.floor(expected * 0.9), Math.max(0, expected - 20_000));
    return c.address === w.address && c.amount <= expected && c.amount >= min && inWindow(w, c);
  };
  for (const w of withdrawals) {
    if (w.row.status.kind !== "confirmed" || !w.row.timestamp) continue;
    const candidates = toWallet.filter((c) => c.address === w.row.address && c.amount === w.pays && inWindow(w.row, c));
    if (candidates.length !== 1) continue;
    const [c] = candidates;
    if (c.purpose || !c.timestamp || withdrawals.some((other) => other !== w && mayPay(other.row, c))) continue;
    names.set(c.txid, { kind: "fromPlatform" });
  }
  return names;
}

/** `rows` with each unlock `names` names, where the engine names none. */
export function withPayoutNames<T extends TxRow>(rows: T[], names: ReadonlyMap<string, TxPurpose>): T[] {
  if (names.size === 0) return rows;
  return rows.map((r) => {
    const purpose = !r.purpose && r.txType === "platformTransfer" ? names.get(r.txid) : undefined;
    return purpose ? { ...r, purpose } : r;
  });
}

function payoutPairs(coreRows: readonly TxRow[], extra: ActivityRow[]): Pair[] {
  if (extra.length === 0 || coreRows.length === 0) return [];
  const byAddress = new Map<string, { idx: number; amount: number; timestamp: number | null }[]>();
  for (let i = 0; i < coreRows.length; i++) {
    const r = coreRows[i];
    if (r.txType === "platformTransfer" && r.amount > 0 && r.address) {
      const list = byAddress.get(r.address) ?? [];
      list.push({ idx: i, amount: r.amount, timestamp: r.timestamp });
      byAddress.set(r.address, list);
    }
  }
  if (byAddress.size === 0) return [];
  const pairs: Pair[] = [];
  for (let ei = 0; ei < extra.length; ei++) {
    const r = extra[ei];
    if (!isSyntheticWithdrawal(r) || r.status.kind !== "confirmed" || !r.address) continue;
    const candidates = byAddress.get(r.address);
    if (!candidates) continue;
    const expected = Math.abs(r.amount);
    const min = Math.min(Math.floor(expected * 0.9), Math.max(0, expected - 20_000));
    for (const c of candidates) {
      if (c.amount > expected || c.amount < min) continue;
      if (c.timestamp !== null && r.timestamp !== null && c.timestamp < r.timestamp - 600) continue;
      const delta = c.timestamp !== null && r.timestamp !== null ? Math.abs(c.timestamp - r.timestamp) : 0;
      pairs.push({ extraIdx: ei, coreIdx: c.idx, delta });
    }
  }
  return pairs;
}

/** Core `rows` with Platform and Shielded's own records: each own lock with what it added (`sources`, every
 * record, so a view that lists none of them still shows the figure the list does), and the records `extra`
 * lists that no Core row already stands for. `competing`: the wallet's Shield locks, paired as one set;
 * `pairUnlinked` false while they are not all read. `reads`: what an own lock without that figure waits for. */
export function activityList(rows: ActivityRow[], more: boolean, extra: ActivityRow[], filter?: SourceFilter, pairing: { sources?: ActivityRow[]; competing?: readonly TxRow[]; pairUnlinked?: boolean; reads?: ArrivalReads } = {}) {
  const sources = pairing.sources ?? extra;
  const paired = pairPlatformFunds(rows, sources);
  const shields = dedupeCoreShields(rows, sources, pairing.competing, pairing.pairUnlinked);
  const kept = new Set<ActivityRow>(shields.extra);
  const funds = new Set(paired.extra.flatMap((row) => (row.platformFund ? [row.platformFund.id] : [])));
  const sourced = new Set(sources);
  const unpaired = extra.filter((row) => (row.platformFund ? funds.has(row.platformFund.id) : !sourced.has(row) || kept.has(row)));
  const remaining = dedupePayouts(rows, unpaired);
  const extraShown = filter ? filterExtra(remaining, filter) : remaining;
  const oldest = more ? (rows.at(-1)?.timestamp ?? null) : null;
  const shown = oldest === null ? extraShown : extraShown.filter((row) => at(row) >= oldest);
  // Stable: on a tie the Core row stays first.
  const named = shields.arrived.size === 0 ? paired.core : paired.core.map((row, idx) => (shields.arrived.has(idx) ? { ...row, arrived: shields.arrived.get(idx) } : row));
  const gaps = named.map((row) => arrivalGap(row, pairing.reads ?? ARRIVALS_READ));
  const core = gaps.some(Boolean) ? named.map((row, idx) => (gaps[idx] ? { ...row, arrivalGap: gaps[idx] } : row)) : named;
  const merged = shown.length === 0 ? core : [...core, ...shown].sort(newestFirst);
  return { rows: merged, extraShown };
}

export function mergeActivity(rows: ActivityRow[], more: boolean, extra: ActivityRow[], competing?: readonly TxRow[], pairUnlinked?: boolean, reads?: ArrivalReads): ActivityRow[] {
  return activityList(rows, more, extra, undefined, { competing, pairUnlinked, reads }).rows;
}

const decorateSource = (row: ActivityRow): RowDecor => {
  const source = rowSource(row);
  if (!source) return {};
  const replaced = isReplacedRow(row);
  const party = contactName(row.counterparty);
  const title = activityRowTitle(row);
  const tag = sourceTag(source);
  return {
    title,
    ...(party ? { party, handle: contactHandle(row.counterparty) } : {}),
    // "Received in Shielded" says it already: one statement, not the title and a chip. A move
    // between the wallet's own balances (Shield, Unshield, Top Up, Withdraw) carries no pool chip:
    // its name says where the money went.
    ...(title.includes(tag) || row.txType === "platformTransfer" ? {} : { tag }),
    ...(replaced ? { note: SourceRowText.replaced, hideAmount: true } : row.amountUnknown ? { note: SourceRowText.amountUnknown, hideAmount: true } : isSettledUnknownRow(row) ? (row.amount === 0 ? { hideAmount: true } : {}) : isMayLandRow(row) ? { note: SourceRowText.mayLand } : {}),
  };
};

/** A lock the engine names a Shield only by the funding account it pays, or a payment whose Shielded row it
 * kept no link to: Shielded's history may say which payment it paid. */
const mayNamePayment = (purpose: TxPurpose | undefined) => !purpose || purpose.kind === "shield" || (purpose.kind === "shieldPayment" && !purpose.activityId);

/** Core `rows` with what a rescanned Shielded history says of them (issue 283): the asset lock
 * of a shield reads as the shield, the asset unlock of a withdrawal as the unshield, as on the
 * device that made them, whose records a restore or a restart does not carry. A lock that paid
 * someone else's Shielded address reads as that payment, naming its Shielded row (`paidFromCore`),
 * which then is its row alone, and the username it paid when one is known. `pendingShields`: the
 * locks Shielded status lists as not applied yet (`ShieldedStatus.pendingShields`), which read as
 * the shield from the moment they exist, before the engine marks them settled. */
export function withShieldedLegs(rows: TxRow[], shielded: readonly ShieldedActivity[] | null | undefined, pendingShields: readonly Pick<PendingShield, "txid" | "recipient" | "recipientUser">[] = []): TxRow[] {
  const shields = new Set<string>(pendingShields.flatMap((p) => (p.recipient ? [] : [p.txid])));
  const payments = new Set<string>(pendingShields.flatMap((p) => (p.recipient ? [p.txid] : [])));
  // A pending payment to a username names them on its Core row, as the engine does once it settles.
  const paidUsers = new Map(pendingShields.flatMap((p) => (p.recipient && p.recipientUser ? [[p.txid, p.recipientUser] as const] : [])));
  const unlocks = new Set<string>();
  const paid = new Map<string, ShieldedActivity>();
  for (const a of shielded ?? []) {
    if (!a.coreTxid) continue;
    if (a.kind === "shieldFromCore") shields.add(a.coreTxid);
    else if (a.kind === "withdrawal") unlocks.add(a.coreTxid);
    else if (a.kind === "sent" && a.paidFromCore) paid.set(a.coreTxid, a);
  }
  if (shields.size === 0 && unlocks.size === 0 && payments.size === 0 && paid.size === 0) return rows;
  return rows.map((r) => {
    const tied = r.txType === "assetLock" && mayNamePayment(r.purpose) ? paid.get(r.txid) : undefined;
    if (tied) {
      const user = tied.contact ?? paidUsers.get(r.txid);
      return { ...r, purpose: { kind: "shieldPayment", activityId: tied.id }, ownMove: false, ...(user && !r.counterparty ? { counterparty: user } : {}) };
    }
    if (r.txType === "assetLock" && !r.purpose && payments.has(r.txid)) {
      const user = paidUsers.get(r.txid);
      return { ...r, purpose: { kind: "shieldPayment", activityId: null }, ...(user && !r.counterparty ? { counterparty: user } : {}) };
    }
    if (r.txType === "assetLock" && !r.purpose && shields.has(r.txid)) return { ...r, purpose: { kind: "shield" } };
    if (r.txType === "platformTransfer" && r.amount > 0 && !r.purpose && unlocks.has(r.txid)) return { ...r, purpose: { kind: "fromShielded" } };
    return r;
  });
}

/** A read the details sheet waits on: `isPending` until it first answers (data or error). */
export interface DetailRead<T> {
  data?: T | null;
  isPending: boolean;
}

/** The details sheet's row, named as its History row is: by Shielded's scan and pending locks, and, for a payout,
 * by `payoutNames`, the same names every list uses. `settling` while a read that may name it has not answered:
 * the sheet then holds the name and icon, for a moment at most. A lock waits only on Shielded's reads. Only a
 * lock or unlock the engine names no move for waits. */
export function detailRow<T extends TxRow>(
  row: T | undefined,
  reads: { shielded: DetailRead<readonly ShieldedActivity[]>; status: DetailRead<ShieldedStatus | null>; names: DetailRead<ReadonlyMap<string, TxPurpose>> },
): { row: T | undefined; settling: boolean } {
  if (!row || (row.txType !== "platformTransfer" && row.txType !== "assetLock")) return { row, settling: false };
  if (row.purpose) {
    if (row.txType !== "assetLock" || !mayNamePayment(row.purpose)) return { row, settling: false };
    return { row: withShieldedLegs([row], reads.shielded.data)[0] as T, settling: row.purpose.kind === "shield" && reads.shielded.isPending };
  }
  const unlock = row.txType === "platformTransfer";
  const settling = reads.shielded.isPending || reads.status.isPending || (unlock && reads.names.isPending);
  const legs = withShieldedLegs([row], reads.shielded.data, reads.status.data?.pendingShields)[0] as T;
  if (legs.purpose || !unlock || !reads.names.data) return { row: legs, settling };
  return { row: withPayoutNames([legs], reads.names.data)[0], settling };
}

export function pendingShieldDispatches(status: ShieldedStatus | null | undefined, isError: boolean): Map<string, PendingDispatch> {
  if (isError || !status) return new Map();
  return new Map(status.pendingShields.map((lock) => [lock.txid, lock.pendingDispatch ?? "queued"]));
}

/** The adds to Platform still on their way, by lock txid: none this version can't finish or Platform refused. */
export function pendingFundTxids(funds: readonly PendingPlatformFund[] | null | undefined, isError: boolean): ReadonlySet<string> {
  return new Set(isError ? [] : finishableFunds(funds).map((f) => f.txid));
}

const SELLER_NAMES: Record<GiftCardPayment["seller"], string> = { piggy: "PiggyCards", ctx: "CTX", bitrefill: "Bitrefill", cardsrelay: "CardsRelay" };

/** The store a gift card's payment is named by, unless the user gave it a label of their own: the checkout labels
 * each payment with its seller (`invoiceRecipient`). */
export const giftCardTitle = (card: GiftCardPayment, label: string | null | undefined): string | null =>
  !label || label === SELLER_NAMES[card.seller] ? card.merchantName : null;

export function decorateActivityRow(
  row: ActivityRow,
  pendingShields: ReadonlyMap<string, PendingDispatch>,
  dexOrders?: ReadonlyMap<string, DexOrder>,
  pendingFunds: ReadonlySet<string> = new Set(),
  giftCards?: ReadonlyMap<string, GiftCardPayment>,
): RowDecor {
  // A transfer on its way is a transfer, pending: where it goes, never "Sent".
  if (row.txType === "assetLock" && !isProblem(row.status)) {
    if (pendingShields.has(row.txid)) return { title: row.purpose?.kind === "shieldPayment" ? t("pay.route.sentToShielded") : t("transfer.status.toShielded"), note: TxTitle.chipPending };
    if (pendingFunds.has(row.txid)) return { title: t("transfer.status.toPlatform"), note: TxTitle.chipPending };
  }
  if (row.arrivalGap) return row.arrivalGap === "reading" ? { readsAmount: true } : { note: SourceRowText.amountUnknown, hideAmount: true };
  // An own move carries no pool chip: "Shield", "Top Up" and "Unshield" say where the money went.
  if (row.txType === "assetLock" && row.purpose?.kind === "shield") {
    return {};
  }
  if (row.txType === "assetLock" && row.platformFund) {
    const transfer = {};
    if (isProblem(row.status) || row.status.dropped) return transfer;
    // On its way, the row is named by where its dispatch stands ("Sent"), not by where the money
    // goes: the Platform chip says that.
    if (row.platformFund.state === "pending") {
      return { tag: sourceTag("platform"), title: pendingDispatchLabel(row.platformFund.pendingDispatch ?? "queued"), note: TxTitle.chipPending };
    }
    return row.label ? transfer : { ...transfer, title: t("transfer.outcome.movedToPlatform") };
  }
  if (!rowSource(row) && row.txType === "platformTransfer" && row.amount > 0 && (row.purpose?.kind === "fromShielded" || row.label === UNSHIELD_LABEL)) {
    return {};
  }
  if (!rowSource(row) && dexOrders && dexOrders.size > 0) {
    const swap = dexOrders.get(normalizeDexTxid(row.txid));
    if (swap) {
      const hasCustomLabel = !!row.label && row.label !== "Dash DEX";
      return {
        ...(hasCustomLabel ? {} : { title: dexOrderRowTitle(swap) }),
        ...(isProblem(row.status) ? {} : { leading: createElement(AssetIcon, { symbol: swap.symbol, chain: swap.chain, size: 30 }) }),
        tag: t("dex.history.tag"),
      };
    }
  }
  const card = giftCards?.get(row.txid);
  if (card) {
    const title = giftCardTitle(card, row.label);
    return {
      ...(title ? { title } : {}),
      ...(card.logo && !isProblem(row.status) ? { leading: createElement(GiftLogo, { logo: card.logo, size: 30 }) } : {}),
      tag: t("explore.merchant.giftCard"),
    };
  }
  return decorateSource(row);
}
