// What decides between the balances isn't all known: Shielded's change from the wallet's last payment isn't found yet,
// or at a start the first look at it, this wallet's own scan of the Dash chain or a quote isn't done, or couldn't be
// read. For someone who used Shielded, a payment whose balance was left to the wallet waits for it, until
// Shielded answers, its time is up or another balance is picked.

import { useEffect, useState } from "react";

import { isAppError, type Backend } from "../../api/backend";
import type { ShieldedStatus, ShieldedSyncInfo } from "../../api/generated/types";
import { creditsToDuffs, SHIELDED_CODES } from "../../api/pending";
import { useShieldedStatus, useShieldedSyncInfo, useWalletScanned } from "../../api/queries";
import { readScanned } from "../../api/walletScanned";
import { t } from "../../i18n";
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

/** Whether its balance is worth waiting for: not for someone who never used Shielded on this device. */
const worthIt = (info: ShieldedSyncInfo): boolean => info.active && info.spendsAvailable && info.account !== "watchOnly" && info.used !== false;

export const comesBack = (status: ShieldedStatus | null): number =>
  !spendsFrom(status) ? 0 : status.unseen === null ? Infinity : creditsToDuffs(status.unseen);

/** No payment from Shielded costs less than this in fees, in duffs: a balance with no more pays nothing. */
const PAYS_NOTHING = 100_000;
const paysNothing = (status: ShieldedStatus): boolean => creditsToDuffs(status.balance) + comesBack(status) <= PAYS_NOTHING;

/** Asks a read that failed again by itself, while it is `wanted`. */
export function useAskAgain({ isError, errorUpdateCount, refetch }: { isError: boolean; errorUpdateCount: number; refetch: () => unknown }, wanted: boolean) {
  useEffect(() => {
    if (!wanted || !isError) return;
    const timer = setTimeout(() => void refetch(), askAgainMs(errorUpdateCount));
    return () => clearTimeout(timer);
  }, [wanted, isError, errorUpdateCount, refetch]);
}

export function useShieldedComing(walletId: string, wanted: boolean): ShieldedComing | undefined {
  const status = useShieldedStatus(walletId, false, wanted);
  const info = useShieldedSyncInfo(walletId, wanted);
  // No Dash leaves Shielded for a payment before this wallet's own scan has reached the tip.
  const scanned = useWalletScanned(walletId, wanted);
  useAskAgain(status, wanted);
  if (!wanted) return NOTHING;
  const back = comesBack(status.data ?? null);
  if (status.data?.ready && (scanned === true || !spendsFrom(status.data) || paysNothing(status.data))) return { start: false, back };
  // A read asked again after it failed says so until it answers.
  if (info.data === undefined) return info.errorUpdatedAt > 0 ? { start: "unread", back } : undefined;
  if (info.data === null || !worthIt(info.data)) return { start: false, back };
  // Until the balance itself is read: the engine can have it before the status answers.
  return { start: status.isError || (status.data === undefined && status.errorUpdatedAt > 0) ? "unread" : "start", back };
}

/** What a form says meanwhile. */
export type ShieldedWait = "start" | "unread" | "back" | "backLong";
/** How long a refresh usually takes: one that takes longer also says how to pay without it. */
export const REFRESH_LIMIT_MS = 10_000;

export function shieldedWaitWords(wait: ShieldedWait): string {
  const way = { balance: sourceLabel("core"), from: t("pay.contact.from.title") };
  switch (wait) {
    case "start": return t("pay.shieldedComes.start", way);
    case "unread": return t("pay.shieldedComes.unread", way);
    case "back": return t("transfer.shielded.card.why.refreshing");
    case "backLong": return t("pay.shieldedComes.back", way);
  }
}

/** Whether `waits` has been so for longer than a refresh usually takes. */
export function useLongWait(waits: boolean): boolean {
  const [long, setLong] = useState(false);
  useEffect(() => {
    if (!waits) return setLong(false);
    const timer = setTimeout(() => setLong(true), REFRESH_LIMIT_MS);
    return () => clearTimeout(timer);
  }, [waits]);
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
 * balance holds the status back. What Shielded holds then, in duffs, for someone who used it: only then its quote is
 * waited for too. `null` for anyone else. */
export async function refuseAtStart(api: ComesApi, walletId: string): Promise<number | null> {
  const info = await api.shieldedSyncInfo(walletId).catch(() => undefined);
  if (info === null || (info && !worthIt(info))) return null;
  if (info && !info.established) throw new ShieldedComes("start");
  const status = await api.shieldedStatus(walletId).catch(() => undefined);
  if (status === undefined) throw new ShieldedComes("unread");
  if (status !== null && !status.ready) throw new ShieldedComes(info ? "start" : "unread");
  if (!spendsFrom(status) || paysNothing(status)) return null;
  if (!(await readScanned(api, walletId))) throw new ShieldedComes("start");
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
  if ((back > 0 || (held !== null && holds > held)) && duffs <= holds + back + more) throw new ShieldedComes("back");
}
