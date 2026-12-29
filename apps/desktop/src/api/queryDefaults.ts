import type { DefaultOptions } from "@tanstack/react-query";

/** Every read and action goes to dw-app, which answers with no network too and knows itself what needs one.
 * React Query's own default would hold them while the web view says "offline": a lock screen that never
 * hears of its unlock, and an action that runs by itself once the network is back. Engine data changes only
 * when a signal says so: no polling, no refetch on focus. */
export const QUERY_DEFAULTS: DefaultOptions = {
  queries: {
    staleTime: Infinity,
    refetchOnWindowFocus: false,
    retry: false,
    networkMode: "always",
    // `networkMode: "always"` alone turns this off. A read that failed, with or without older data, counts as
    // stale and is made again; one that succeeded is not.
    refetchOnReconnect: true,
  },
  mutations: { networkMode: "always" },
};

/** For the few reads that answer a missing network with a success ("sign in again", only what is stored
 * here, "unknown", "couldn't open"): that answer would stay after the network is back, so they wait for it instead. */
export const WAITS_FOR_NETWORK = { networkMode: "online" } as const;
