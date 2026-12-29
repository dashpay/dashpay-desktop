// Explore's reads and writes over dw-app's `explore_*` commands (api/explore.rs). Every key starts
// with "explore" and the network's folder name: another network reads another directory.

import { useInfiniteQuery, useMutation, useQueries, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import * as cmd from "../api/generated/commands";
import { useUi } from "../app/ui";
import { useServiceAgreed } from "../services/agreed";
import type { AtmQuery, Coord, ExploreStatus, MerchantPage, MerchantQuery, MerchantSummary } from "../api/generated/types";

const exploreKeys = {
  status: (net: string) => ["explore", net, "status"] as const,
  merchants: (net: string, q: Omit<MerchantQuery, "offset"> | null) => ["explore", net, "merchants", q] as const,
  merchant: (net: string, id: string, at: Coord | null) => ["explore", net, "merchant", id, at] as const,
  giftStores: (net: string, q: GiftStoresQuery) => ["explore", net, "giftStores", q] as const,
  atms: (net: string, q: Omit<AtmQuery, "offset">) => ["explore", net, "atms", q] as const,
  places: (net: string, text: string) => ["explore", net, "places", text] as const,
  territories: (net: string) => ["explore", net, "territories"] as const,
  logo: (net: string, id: string, ctx: boolean, piggy: boolean) => ["explore", net, "logo", id, ctx, piggy] as const,
};

// The sync reports "offline" itself, and starts these again: the network's return alone reads nothing.
const LOCAL = { refetchOnReconnect: false } as const;

/** Paged lists: the next page starts after the last row read, until `total`. */
const PAGED = {
  ...LOCAL,
  initialPageParam: 0,
  getNextPageParam: (last: { items: unknown[]; total: number; offset: number }) => (last.offset + last.items.length < last.total ? last.offset + last.items.length : undefined),
  staleTime: 5 * 60_000,
} as const;

export function useExploreStatus(net: string) {
  return useQuery({ queryKey: exploreKeys.status(net), queryFn: () => cmd.exploreStatus(), staleTime: Infinity, ...LOCAL });
}

/** The directory's data changed: every list reads again. */
function directoryChanged(client: QueryClient, net: string, status: ExploreStatus) {
  const before = client.getQueryData<ExploreStatus>(exploreKeys.status(net));
  client.setQueryData(exploreKeys.status(net), status);
  if (before?.installed?.timestamp !== status.installed?.timestamp) {
    void client.invalidateQueries({ predicate: (q) => q.queryKey[0] === "explore" && q.queryKey[2] !== "status" });
  }
}

export function useExploreSync(net: string) {
  const client = useQueryClient();
  return useMutation({
    mutationKey: ["explore", net, "sync"],
    mutationFn: (force: boolean) => cmd.exploreSync(force),
    onSuccess: (status) => directoryChanged(client, net, status),
  });
}

export function useExploreConsent(net: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (agreed: boolean) => cmd.exploreConsent(agreed),
    onSuccess: (status) => directoryChanged(client, net, status),
  });
}

/** The directory's merchants for `q`; a `null` query has none. */
export function useMerchants(net: string, q: MerchantQuery | null, enabled: boolean) {
  const { offset: _offset, ...key } = q ?? {};
  return useInfiniteQuery({
    ...PAGED,
    queryKey: exploreKeys.merchants(net, q && (key as Omit<MerchantQuery, "offset">)),
    queryFn: async ({ pageParam }): Promise<MerchantPage> => (q ? cmd.exploreMerchants({ ...q, offset: pageParam }) : { items: [], total: 0, offset: 0 }),
    enabled,
    placeholderData: (prev) => prev,
  });
}

export function useAtms(net: string, q: AtmQuery, enabled: boolean) {
  const { offset: _offset, ...key } = q;
  return useInfiniteQuery({
    ...PAGED,
    queryKey: exploreKeys.atms(net, key),
    queryFn: ({ pageParam }) => cmd.exploreAtms({ ...q, offset: pageParam }),
    enabled,
    placeholderData: (prev) => prev,
  });
}

/** How many gift card merchants a query may list before they stop being read up front. */
const GIFT_STORES_MAX = 1000;
const GIFT_STORES_PAGE = 50;

type GiftStoresQuery = Omit<MerchantQuery, "offset" | "limit">;

/** Whether `a`'s stores may stand in while `b`'s are read: the same places, for another search. A new
 * place to measure from changes which stores there are only in Nearby. */
export function sameGiftStorePlaces(a: GiftStoresQuery, b: GiftStoresQuery): boolean {
  const places = (q: GiftStoresQuery) => JSON.stringify([q.scope, q.radiusKm, q.bounds ?? null, q.territory, q.scope === "nearby" ? q.at : null]);
  return places(a) === places(b);
}

/** Every merchant sold by gift card that a merchant query finds, all pages, by name, so Stores knows
 * from its first page which provider merchants the directory lists and where a favorite on a later
 * page is; `null` past `GIFT_STORES_MAX` (or while reading). */
export function useGiftCardStores(net: string, q: MerchantQuery, enabled: boolean) {
  const { offset: _offset, limit: _limit, ...rest } = q;
  const key: GiftStoresQuery = { ...rest, payment: "giftCard", sort: "name" };
  return useQuery({
    ...LOCAL,
    queryKey: exploreKeys.giftStores(net, key),
    queryFn: async (): Promise<MerchantSummary[] | null> => {
      const stores: MerchantSummary[] = [];
      for (;;) {
        const page = await cmd.exploreMerchants({ ...key, offset: stores.length, limit: GIFT_STORES_PAGE });
        if (page.total > GIFT_STORES_MAX) return null;
        stores.push(...page.items);
        if (page.items.length === 0 || stores.length >= page.total) return stores;
      }
    },
    enabled,
    staleTime: 5 * 60_000,
    // While a new search reads its merchants, the last ones stand in: the rows do not blink per key.
    placeholderData: (prev, last) => (last && sameGiftStorePlaces(last.queryKey[3], key) ? prev : undefined),
  });
}

export function useMerchant(net: string, id: string | null, at: Coord | null) {
  return useQuery({
    ...LOCAL,
    queryKey: exploreKeys.merchant(net, id ?? "", at),
    queryFn: () => cmd.exploreMerchant(id!, at),
    enabled: id !== null,
    staleTime: 5 * 60_000,
  });
}

export function usePlaces(net: string, text: string, enabled: boolean) {
  return useQuery({
    ...LOCAL,
    queryKey: exploreKeys.places(net, text.trim().toLowerCase()),
    queryFn: () => cmd.explorePlaces(text),
    enabled: enabled && text.trim().length >= 2,
    staleTime: Infinity,
    placeholderData: (prev) => prev,
  });
}

export function useTerritories(net: string, enabled: boolean) {
  return useQuery({ queryKey: exploreKeys.territories(net), queryFn: () => cmd.exploreTerritories(), enabled, staleTime: Infinity, ...LOCAL });
}

/** The gift card sellers whose logo hosts may be read: on for `net`, and agreed to. */
function useLogoSellers(net: string) {
  const ctx = useUi((s) => s.prefs.ctxGiftCardsNetworks.includes(net));
  const piggy = useUi((s) => s.prefs.giftCardsNetworks.includes(net));
  return { ctx: useServiceAgreed("ctx") && ctx, piggy: useServiceAgreed("piggy") && piggy };
}

/** A merchant's logo; one on a gift card seller's host only while that seller may be read. */
export function useMerchantLogo(net: string, id: string, hasLogo: boolean) {
  const { ctx, piggy } = useLogoSellers(net);
  return useQuery({
    ...LOCAL,
    queryKey: exploreKeys.logo(net, id, ctx, piggy),
    queryFn: () => cmd.exploreLogo(id, ctx, piggy),
    enabled: hasLogo,
    staleTime: Infinity,
    gcTime: 30 * 60_000,
    retry: false,
  });
}

/** The logos already fetched for these merchants (rows fetch them as they scroll near view); never
 * fetches one itself. */
export function useCachedLogos(net: string, ids: readonly string[]): Map<string, string> {
  const { ctx, piggy } = useLogoSellers(net);
  const results = useQueries({
    queries: ids.map((id) => ({ ...LOCAL, queryKey: exploreKeys.logo(net, id, ctx, piggy), queryFn: () => cmd.exploreLogo(id, ctx, piggy), enabled: false, staleTime: Infinity, gcTime: 30 * 60_000 })),
  });
  const out = new Map<string, string>();
  results.forEach((r, i) => {
    if (typeof r.data === "string") out.set(ids[i], r.data);
  });
  return out;
}
