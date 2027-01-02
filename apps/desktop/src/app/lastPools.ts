import { queryOptions, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import type { HomePools } from "../api/generated/types";
import { keys, useBackend } from "../api/queries";
import type { PoolReading } from "../format/homeBalance";

/** Shielded's and Platform's last figures on this install, per network and wallet: Home counts them
 * while a cold start reads the pools again (the engine has no figure until its account is open),
 * with a syncing mark, and the fresh figure replaces them in place. They are kept in the app's data
 * folder (`homePools`: the app database, out of backups, deleted with the wallet), read only once
 * the wallet is open; an earlier build kept them in the web view's storage, read once and deleted. */
const LEGACY_PREFIX = "dashpay.last-pools:";

type Pool = "shielded" | "platform";
const NONE: HomePools = { shielded: null, platform: null };

const legacyKey = (network: string, walletId: string) => `${LEGACY_PREFIX}${network}:${walletId}`;
const figure = (n: unknown): number | null => (typeof n === "number" && Number.isSafeInteger(n) && n >= 0 ? n : null);

/** The figures an earlier build left in the web view's storage (`dropLegacyPools` deletes them). */
export function readLegacyPools(network: string, walletId: string): HomePools | null {
  try {
    const raw = localStorage.getItem(legacyKey(network, walletId));
    if (raw === null) return null;
    const value: unknown = JSON.parse(raw);
    if (!value || typeof value !== "object") return null;
    const v = value as Record<string, unknown>;
    const pools = { shielded: figure(v.shielded), platform: figure(v.platform) };
    return pools.shielded === null && pools.platform === null ? null : pools;
  } catch {
    return null;
  }
}

/** Deletes `walletId`'s entry on `network`, and every other network's (only the open one's moves in). */
export function dropLegacyPools(network: string, walletId: string): void {
  try {
    const keys: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k !== null) keys.push(k);
    }
    for (const k of keys) if (k.startsWith(LEGACY_PREFIX) && (k === legacyKey(network, walletId) || !k.startsWith(`${LEGACY_PREFIX}${network}:`))) localStorage.removeItem(k);
  } catch {
    return;
  }
}

/** Deletes what an earlier build left in the web view's storage for `walletId`, on every network. */
export function forgetLegacyPools(walletId: string, storageKeys: readonly string[]): void {
  try {
    for (const k of storageKeys) if (k.startsWith(LEGACY_PREFIX) && k.endsWith(`:${walletId}`)) localStorage.removeItem(k);
  } catch {
    return;
  }
}

/** The figures to keep after `readings`: a fresh one replaces, a pool the wallet no longer has is
 * dropped, one still loading or failed keeps its last. */
export function nextPools(last: HomePools, readings: Record<Pool, PoolReading>): HomePools {
  const next = { ...last };
  for (const pool of ["shielded", "platform"] as const) {
    const r = readings[pool];
    if (typeof r === "number") next[pool] = r;
    else if (r === "absent") next[pool] = null;
  }
  return next;
}

/** Each wallet's writes in order: a later figure never lands under an earlier one. */
const writes = new Map<string, Promise<unknown>>();
function keep(b: ReturnType<typeof useBackend>, walletId: string, pools: HomePools): Promise<boolean> {
  const done = (writes.get(walletId) ?? Promise.resolve()).then(() => b.setHomePools(walletId, pools)).then(
    () => true,
    () => false,
  );
  writes.set(walletId, done);
  return done;
}

/** The kept figures, with an earlier build's moved in where none are kept yet; the earlier entry is
 * deleted once it is in (or not needed), and other networks' with it. */
async function readHomePools(b: ReturnType<typeof useBackend>, network: string, walletId: string): Promise<HomePools> {
  const kept = await b.homePools(walletId);
  const legacy = readLegacyPools(network, walletId);
  if (!legacy || kept.shielded !== null || kept.platform !== null) {
    dropLegacyPools(network, walletId);
    return kept;
  }
  if (await keep(b, walletId, legacy)) dropLegacyPools(network, walletId);
  return legacy;
}

export interface ShownPools {
  shielded: PoolReading;
  platform: PoolReading;
  /** The pool shows its last figure from an earlier session: still being read, or its read failed. */
  lastKnown: Record<Pool, boolean>;
  /** The kept figures are still being read (a local read, one round trip). */
  pending: boolean;
  /** The pool has a kept figure on this install, zero included. */
  stored: Record<Pool, boolean>;
}

const keptPools = (b: ReturnType<typeof useBackend>, network: string, walletId: string) =>
  queryOptions({ queryKey: keys.homePools(walletId), queryFn: () => readHomePools(b, network, walletId), staleTime: Infinity, retry: false });

/** The last figures read on this device, as Home shows them while it reads the pools again; `undefined` until they are
 * read. A figure never read is `null`. */
export function useKeptPools(network: string, walletId: string): HomePools | undefined {
  return useQuery(keptPools(useBackend(), network, walletId)).data;
}

/** The pools as Home counts them: a pool still loading, or whose first read failed, shows its last
 * figure from an earlier session where there is one. `fresh` is what the engine said (no estimate),
 * kept for the next start once the kept figures have been read. `shieldedReadable`: false while the
 * Shielded account cannot be read (locked, mixing-only, watch-only); its old figure is not shown as
 * if a read were coming. */
export function useShownPools(network: string, walletId: string, shown: Record<Pool, PoolReading>, fresh: Record<Pool, PoolReading>, shieldedReadable = true): ShownPools {
  const b = useBackend();
  const client = useQueryClient();
  const kept = useQuery(keptPools(b, network, walletId));
  const { shielded: freshShielded, platform: freshPlatform } = fresh;
  const read = kept.data;
  useEffect(() => {
    if (!read) return;
    const next = nextPools(read, { shielded: freshShielded, platform: freshPlatform });
    if (next.shielded === read.shielded && next.platform === read.platform) return;
    client.setQueryData(keys.homePools(walletId), next);
    void keep(b, walletId, next);
  }, [b, client, walletId, read, freshShielded, freshPlatform]);
  const last = read ?? NONE;
  const stands = (pool: Pool, r: PoolReading) => (r === "loading" || r === "failed") && last[pool] !== null && (pool !== "shielded" || shieldedReadable);
  return {
    shielded: stands("shielded", shown.shielded) ? last.shielded! : shown.shielded,
    platform: stands("platform", shown.platform) ? last.platform! : shown.platform,
    lastKnown: { shielded: stands("shielded", shown.shielded), platform: stands("platform", shown.platform) },
    pending: kept.isPending,
    stored: { shielded: last.shielded !== null, platform: last.platform !== null },
  };
}
