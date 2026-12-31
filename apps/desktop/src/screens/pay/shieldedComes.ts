// What decides between the balances isn't all known: Shielded's change from the wallet's last payment isn't found yet,
// or at a start the first look at it, this wallet's own scan of the Dash chain or a quote isn't done, or couldn't be
// read. For someone who has had Dash in Shielded, a payment whose balance was left to the wallet waits for it, until
// Shielded answers, its time is up or another balance is picked.

import { useEffect, useState } from "react";

import { isAppError, type Backend } from "../../api/backend";
import type { ShieldedStatus, ShieldedSyncInfo } from "../../api/generated/types";
import { creditsToDuffs, SHIELDED_CODES } from "../../api/pending";
import { useShieldedStatus, useShieldedSyncInfo, useWalletScanned } from "../../api/queries";
import { readScanned } from "../../api/walletScanned";
import { t } from "../../i18n";
import { shieldedMoved } from "../../shielded/flow";
import { spendsFrom } from "../giftCards/funding";
import { sourceLabel } from "./fromBalance";
import { askAgainMs, PayFundingUnread } from "./model";

/** `start`: whether Shielded can pay isn't known yet (`unread`: reading it failed). `back`: what is still to come to it,
 * in duffs; `Infinity` while that isn't known. */
export interface ShieldedComing {
  start: false | "start" | "unread";
  back: number;
}
const NOTHING: ShieldedComing = { start: false, back: 0 };

const canPay = (info: ShieldedSyncInfo): boolean => info.active && info.spendsAvailable && info.account !== "watchOnly";
/** Whether its balance is worth waiting for: not where this device never found any, and what is `read` of it neither. */
const worthIt = (info: ShieldedSyncInfo, read: ShieldedStatus | null | undefined): boolean =>
  canPay(info) && (info.used !== false || (!!read?.ready && !paysNothing(read)));

export const comesBack = (status: ShieldedStatus | null): number =>
  !spendsFrom(status) ? 0 : status.unseen === null ? Infinity : creditsToDuffs(status.unseen);

/** No payment from Shielded costs less than this in fees, in duffs: a balance with no more pays nothing. */
const PAYS_NOTHING = 100_000;
const paysNothing = (status: ShieldedStatus): boolean => !paysAll(status, 0);
/** Whether what Shielded holds, or is still to get back, may pay `duffs`; `null`: any amount. */
export const paysAll = (status: ShieldedStatus, duffs: number | null): boolean => creditsToDuffs(status.balance) + comesBack(status) > PAYS_NOTHING + (duffs ?? 0);

/** Asks a read that failed again by itself, while it is `wanted`. */
export function useAskAgain({ isError, errorUpdateCount, refetch }: { isError: boolean; errorUpdateCount: number; refetch: () => unknown }, wanted: boolean) {
  useEffect(() => {
    if (!wanted || !isError) return;
    const timer = setTimeout(() => void refetch(), askAgainMs(errorUpdateCount));
    return () => clearTimeout(timer);
  }, [wanted, isError, errorUpdateCount, refetch]);
}

/** `duffs`: the payment, once known: too much for Shielded, it doesn't wait for its turn. `direct`: it stays in Shielded,
 * so it needs nothing of the wallet's scan of the Dash chain. */
export function useShieldedComing(walletId: string, wanted: boolean, { duffs = null, direct = false }: { duffs?: number | null; direct?: boolean } = {}): ShieldedComing | undefined {
  const status = useShieldedStatus(walletId, false, wanted);
  const info = useShieldedSyncInfo(walletId, wanted);
  // Until this wallet's own scan has reached the tip, Dash that leaves Shielded for a payment may not show in it
  // (walletScanned.ts).
  const scanned = useWalletScanned(walletId, wanted);
  useAskAgain(status, wanted);
  if (!wanted) return NOTHING;
  const back = comesBack(status.data ?? null);
  if (status.data?.ready && (scanned === true || direct || !spendsFrom(status.data) || !paysAll(status.data, duffs))) return { start: false, back };
  // A read asked again after it failed says so until it answers.
  if (info.data === undefined) return info.errorUpdatedAt > 0 ? { start: "unread", back } : undefined;
  if (info.data === null || !worthIt(info.data, status.data)) return { start: false, back };
  // Until the balance itself is read: the engine can have it before the status answers.
  return { start: status.isError || (status.data === undefined && status.errorUpdatedAt > 0) ? "unread" : "start", back };
}

/** What a form says meanwhile. */
export type ShieldedWait = "start" | "unread" | "back" | "backLong";
/** How long a refresh usually takes: one that takes longer also says how to pay without it. */
export const REFRESH_LIMIT_MS = 10_000;
/** How long a check of the payment usually takes: one held back by a refresh for longer says so. */
export const CHECK_LIMIT_MS = 3_000;

export function shieldedWaitWords(wait: ShieldedWait): string {
  const way = { balance: sourceLabel("core"), from: t("pay.contact.from.title") };
  switch (wait) {
    case "start": return t("pay.shieldedComes.start", way);
    case "unread": return t("pay.shieldedComes.unread", way);
    case "back": return t("transfer.shielded.card.why.refreshing");
    case "backLong": return t("pay.shieldedComes.back", way);
  }
}

/** What a payment waits for while Dash may still come to Shielded: the change of the last one or, where nobody knows
 * whether any does and none was made since the app started, the balance itself. */
export const comesWait = (status: ShieldedStatus | null | undefined): "back" | "start" => (status?.unseen === null && !shieldedMoved() ? "start" : "back");

/** Whether `waits` has been so for longer than `ms`. */
export function useLongWait(waits: boolean, ms = REFRESH_LIMIT_MS): boolean {
  const [long, setLong] = useState(false);
  useEffect(() => {
    if (!waits) return setLong(false);
    const timer = setTimeout(() => setLong(true), ms);
    return () => clearTimeout(timer);
  }, [waits, ms]);
  return waits && long;
}

/** A payment left to the wallet, refused while Shielded may still pay it. The form asks again by itself. */
export class ShieldedComes extends PayFundingUnread {
  constructor(readonly wait: "start" | "unread" | "back") {
    super(shieldedWaitWords(wait === "back" ? "backLong" : wait));
  }
}

type ComesApi = Pick<Backend, "shieldedStatus" | "shieldedSyncInfo" | "syncStatus" | "walletScanHeight">;

/** Throws until it is known whether Shielded can pay. The engine's own state is asked first, as the first look at the
 * balance holds the status back. What Shielded holds then, in duffs, for someone who has any: only then its quote is
 * waited for too. `null` for anyone else, and before the wallet's own scan is done where `duffs` is too much for Shielded. */
export async function refuseAtStart(api: ComesApi, walletId: string, duffs: number): Promise<number | null> {
  const info = await api.shieldedSyncInfo(walletId).catch(() => undefined);
  if (info === null || (info && !canPay(info)) || (info?.used === false && !info.established)) return null;
  if (info && !info.established) throw new ShieldedComes("start");
  const status = await api.shieldedStatus(walletId).catch(() => undefined);
  if (info?.used === false && !status?.ready) return null;
  if (status === undefined) throw new ShieldedComes("unread");
  if (status !== null && !status.ready) throw new ShieldedComes(info ? "start" : "unread");
  if (!spendsFrom(status) || paysNothing(status)) return null;
  if (!(await readScanned(api, walletId))) {
    if (!paysAll(status, duffs)) return null;
    throw new ShieldedComes("start");
  }
  return creditsToDuffs(status.balance);
}

/** What Shielded says where it can't make a payment, whenever it is asked. Anything else is no answer. */
const CANT: readonly string[] = [
  SHIELDED_CODES.insufficientFunds, SHIELDED_CODES.belowMinimum, SHIELDED_CODES.tooManyNotes, SHIELDED_CODES.poolTooSmall,
  SHIELDED_CODES.notActive,
];

/** Shielded's own answer that it can't make a payment; a failure to answer is thrown. */
export function saysNo(e: unknown): null {
  if (e instanceof PayFundingUnread) throw e;
  if (!isAppError(e) || !CANT.includes(e.code)) throw new ShieldedComes("unread");
  return null;
}

/** Throws while what is still to come to Shielded, or came since it was asked and held `held`, may pay `duffs` with
 * `more` duffs of another balance. `held`: `refuseAtStart`'s. */
export async function refuseWhileBack(api: ComesApi, walletId: string, duffs: number, held: number | null, more = 0): Promise<void> {
  const status = await api.shieldedStatus(walletId).catch(() => undefined);
  if (status === undefined && held !== null) throw new ShieldedComes("unread");
  if (!status) return;
  const back = comesBack(status);
  const holds = creditsToDuffs(status.balance);
  if ((back > 0 || (held !== null && holds > held)) && duffs <= holds + back + more) throw new ShieldedComes(back > 0 ? comesWait(status) : "back");
}
