import type { Backend } from "../api/backend";
import { earlierPaymentsInTime, routeOpen } from "../api/pending";
import type { KnownPayee, ShieldedStatus, ShieldPayee, TipAddresses, TipKindName } from "../api/generated/types";
import { shortId } from "../contacts/model";

export interface TipRecipient {
  walletId: string;
  identity: string;
  username: string | null;
  kind: TipKindName;
  address: string;
  /** The Dash address they publish, where it was read. */
  dash?: string | null;
  /** The wallet chose this address of those they publish, not the user. */
  chosen?: boolean;
  /** The user chose it by what pays: a balance picked before they entered whom to pay, coins, a fee rate. */
  before?: boolean;
  /** The user set under Advanced, for them, what the Dash wallet pays with. */
  byAdvanced?: boolean;
}

/** A contact as whom a payment pays. Which addresses they publish is not read for it: an earlier payment to them is
 * known by their identity. */
export const knownContact = (contact: string): KnownPayee => ({ identity: contact, shielded: null, dash: null });

/** `tip` as a payment names whom it pays. */
export const shieldPayee = (tip: Pick<TipRecipient, "identity" | "username" | "dash">): ShieldPayee => ({ identity: tip.identity, username: tip.username, dash: tip.dash ?? null });

export class TipChanged extends Error {}
/** An earlier payment that may still go through holds this one (`earlierPayment`). */
export class TipPending extends Error {}

/** Who a payment to a username pays, as its review says it: the verified username. */
export const tipName = (tip: Pick<TipRecipient, "identity" | "username">): string => (tip.username ? `@${tip.username}` : shortId(tip.identity));

/** Rejects unless `tip` still receives at `address`; where the wallet chose that one (`chosen`), also while an earlier
 * payment to them is open, a two-step one to that address or one to the Shielded address they publish, or while that
 * can't be read (`TipPending`). Where the user chose it before they entered whom to pay (`before`), also while a two-step
 * payment to it is open. */
export async function verifyTip(api: Partial<Pick<Backend, "dashpayTipAddresses" | "shieldedStatus" | "shieldedSyncInfo" | "earlierPayments" | "sendRoutes">>, walletId: string, tip: TipRecipient, address: string) {
  if (!api.dashpayTipAddresses || tip.walletId !== walletId || address !== tip.address) throw new TipChanged();
  const fresh = await api.dashpayTipAddresses(walletId, tip.identity, tip.username).catch(() => null);
  if (fresh?.[tip.kind] !== address) throw new TipChanged();
  if (tip.kind === "shielded") return;
  if (tip.chosen ? !(await noneOpen(api, walletId, tip, fresh.shielded)) : tip.before && (await twoStepOpen(api, walletId, tip.address))) throw new TipPending();
}

/** A two-step payment to `address` is open, or that can't be read. */
const twoStepOpen = async (api: Partial<Pick<Backend, "sendRoutes">>, walletId: string, address: string): Promise<boolean> => {
  const routes = await Promise.resolve(api.sendRoutes?.(walletId)).catch(() => null);
  return routes === null || !!routes?.some((r) => routeOpen(r) && r.recipient === address);
};

/** No payment to them, from either balance, is open, by a read of its own. Where nothing of Shielded was ever used on this
 * device, by a scan that went through all of it here, no payment from it is: its status, which waits for a scan that
 * runs, isn't asked. Nor before that scan, where the user set what pays them (`byAdvanced`). */
async function noneOpen(api: Partial<Pick<Backend, "shieldedStatus" | "shieldedSyncInfo" | "earlierPayments" | "sendRoutes">>, walletId: string, tip: TipRecipient, shielded: string | null): Promise<boolean> {
  try {
    if (await twoStepOpen(api, walletId, tip.address)) return false;
    if (!shielded) return true;
    const info = await Promise.resolve(api.shieldedSyncInfo?.(walletId)).catch(() => null);
    if (!(info?.active && info.used === false && (info.lookedBefore === true || tip.byAdvanced))) {
      const status = await api.shieldedStatus?.(walletId);
      if (!status) return true;
      if (spendsUnread(status) || earlierPayment(status) || mayStandInTheWay(status, shielded, tip)) return false;
    }
    return (await earlierPaymentsInTime({ earlierPayments: api.earlierPayments! }, walletId, shielded, shieldPayee(tip))).length === 0;
  } catch {
    return false;
  }
}

type Earlier = Pick<ShieldedStatus, "held" | "unresolvedSpends" | "unrecordedSpends">;
/** An earlier payment may still go through, so one from the Dash wallet to a username now could pay it twice: a
 * Shielded spend held, unresolved or of lost record. Those of the Dash wallet are the engine's (`earlierPayments`). */
export const earlierPayment = (s: Earlier): boolean =>
  BigInt(s.held) !== 0n || s.unresolvedSpends.length > 0 || s.unrecordedSpends.length > 0;

/** The status doesn't know its account's spends yet, so not whether one is open. */
export const spendsUnread = (s: Pick<ShieldedStatus, "account">): boolean => s.account === "binding";

/** Whether an open payment of the Dash wallet may stand between them and a new one: `earlierPayments` is waited for. */
export const mayStandInTheWay = (s: Pick<ShieldedStatus, "pendingShields">, address: string | null, tip?: Pick<TipRecipient, "identity">): boolean =>
  s.pendingShields.some((p) => !p.said && (!!p.recipientUnavailable || (address !== null && p.recipient === address) || (!!tip && p.recipientUser?.identity === tip.identity)));

export type Published = Pick<TipAddresses, TipKindName>;
type Source = "core" | "mixed" | "shielded" | "platform";

const PAYS: Record<Source, TipKindName> = { core: "core", mixed: "core", shielded: "shielded", platform: "platform" };
const PREFERRED: readonly TipKindName[] = ["shielded", "core", "platform"];

export const publishedKinds = (p: Published): TipKindName[] => PREFERRED.filter((k) => !!p[k]);

/** The published address `source` pays, or `null`: the address of its own kind; the Dash wallet pays a Shielded one
 * when they publish no Dash address, and Shielded a Dash one when they publish no Shielded address. */
export const kindFrom = (source: Source, p: Published): TipKindName | null =>
  p[PAYS[source]] ? PAYS[source] : source === "core" && p.shielded ? "shielded" : source === "shielded" && p.core ? "core" : null;

/** Where a payment to a username starts: the first published address whose own balance holds funds,
 * Shielded first; with no such balance, the first published one. `undefined` while a balance that
 * could decide is unread, `null` when nothing is published. With a balance `picked` already it is never an
 * address that one can't pay in one payment, if they publish another it can: the form would have no Review. */
export function startKind(p: Published, funds: Record<TipKindName, number | undefined>, picked: Source | null = null): TipKindName | null | undefined {
  const kinds = publishedKinds(p);
  const kind = kinds.find((k) => funds[k] === undefined || funds[k]! > 0) ?? kinds[0] ?? null;
  if (kind && funds[kind] === undefined) {
    if (!picked) return undefined;
    // Unread, but the balance picked may leave the same address whether that one holds funds or not.
    const [held, empty] = [1, 0].map((duffs) => startKind(p, { ...funds, [kind]: duffs }, picked));
    return held === empty ? held : undefined;
  }
  if (!kind || !picked || PAYS[picked] === kind || (picked === "core" && kind === "shielded")) return kind;
  return kindFrom(picked, p) ?? kind;
}
