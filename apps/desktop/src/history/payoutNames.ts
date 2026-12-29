// The names of the wallet's own payouts (`payoutNames`), read once for Home, every Activity view and the details
// sheet, so one row carries one name everywhere.

import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import type { HistoryRows, PlatformActivity, ShieldedActivity, TxPurpose } from "../api/generated/types";
import { keys, useBackend, usePlatformActivity, useShieldedHistory } from "../api/queries";
import { payoutNames, type DetailRead } from "./sourceRows";

/** The engine's largest page: every Core unlock that pays the wallet, in one read. More than this names nothing. */
const UNLOCKS_READ = 500;

const NONE: ReadonlyMap<string, TxPurpose> = new Map();

type Read<T> = { data?: T | null; isError: boolean };

/** The names the three reads give. A read that failed, the last one included even with an earlier answer kept, or
 * one with no answer yet, names nothing: the record it missed could be the rival. A build without Shielded answers
 * `null`: no Shielded withdrawal exists. */
export function namesFrom(unlocks: Read<HistoryRows>, platform: Read<PlatformActivity[]>, shielded: Read<ShieldedActivity[]>): ReadonlyMap<string, TxPurpose> {
  if (unlocks.isError || platform.isError || shielded.isError || shielded.data === undefined) return NONE;
  if (!unlocks.data || !platform.data) return NONE;
  return payoutNames(unlocks.data.rows, unlocks.data.nextCursor === null, platform.data, shielded.data ?? []);
}

/** Whether any record could name an unlock: a done Platform move to the Dash wallet with its recorded payout. Only
 * then is every unlock read (`history_page` builds every record of the wallet in the engine). */
export function namesAnyPayout(platform: readonly PlatformActivity[] | null | undefined): boolean {
  return !!platform?.some((a) => a.kind === "moveToCore" && a.state === "done" && a.expectedDuffs !== null);
}

/** Each own payout's name by txid; `isPending` until every read it needs has answered. */
export function usePayoutNames(walletId: string, enabled = true): DetailRead<ReadonlyMap<string, TxPurpose>> {
  const b = useBackend();
  const platform = usePlatformActivity(walletId, enabled);
  const needed = enabled && namesAnyPayout(platform.data);
  const unlocks = useQuery({
    queryKey: keys.payoutUnlocks(walletId),
    queryFn: () => b.historyPage(walletId, { sort: "newestFirst", cursor: null, limit: UNLOCKS_READ, categories: [], types: ["platformTransfer"], text: null }),
    enabled: needed,
    retry: false,
  });
  const shielded = useShieldedHistory(walletId, needed);
  const data = useMemo(
    () => (needed ? namesFrom(unlocks, platform, shielded) : NONE),
    [needed, unlocks.data, unlocks.isError, platform.data, platform.isError, shielded.data, shielded.isError],
  );
  return { data, isPending: enabled && (platform.isPending || (needed && (unlocks.isPending || shielded.isPending))) };
}
